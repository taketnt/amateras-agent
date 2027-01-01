//! Move transcript snapshots between profiles under an exclusive host lease.
pub use super::_base::AdminFile as SQLiteProfileRepairAdmin;
use super::_base::{facts, fail, io_error, sql};
use crate::persistence::{
    core::{
        admin::{AdminResult, Facts, MoveOutcome, ProfileRepairAdmin, RoutingRow},
        keys::session_key_profile,
    },
    sqlite::conversation::_store::{
        local::{API_BINDING_PREFIX, POLICY_PREFIX},
        sql_common::ensure_store_schema,
    },
};
use rusqlite::{
    params, params_from_iter,
    types::{Value as Cell, ValueRef},
    Connection, OptionalExtension, TransactionBehavior,
};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

fn write<T>(
    file: &SQLiteProfileRepairAdmin,
    op: impl FnOnce(&Connection) -> AdminResult<T>,
) -> AdminResult<T> {
    file.require_writable("profile repair")?;
    let _lease = file.host()?.exclusive(file.path())?;
    if !file.host()?.holders(file.path())?.is_empty() {
        return Err(fail("profile database is busy"));
    }
    let mut db = file.writer("profile repair")?;
    let tx = db
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(sql)?;
    ensure_store_schema(&tx).map_err(sql)?;
    let result = op(&tx)?;
    tx.commit().map_err(sql)?;
    Ok(result)
}
fn exists(db: &Connection, table: &str) -> AdminResult<bool> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name=?)",
        [table],
        |r| r.get(0),
    )
    .map_err(sql)
}
fn present(db: &Connection, id: &str) -> AdminResult<bool> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sessions WHERE id=?)",
        [id],
        |r| r.get(0),
    )
    .map_err(sql)
}
fn ledgered(db: &Connection, id: &str) -> AdminResult<bool> {
    for (table, col) in [
        ("session_admissions", "target_session_id"),
        ("worker_executions", "session_id"),
    ] {
        if exists(db, table)?
            && db
                .query_row(
                    &format!("SELECT EXISTS(SELECT 1 FROM {table} WHERE {col}=?)"),
                    [id],
                    |r| r.get::<_, bool>(0),
                )
                .map_err(sql)?
        {
            return Ok(true);
        }
    }
    Ok(false)
}
fn fetch(db: &Connection, q: &str, args: impl rusqlite::Params) -> AdminResult<Vec<Facts>> {
    let mut stmt = db.prepare(q).map_err(sql)?;
    let mut rows = stmt.query(args).map_err(sql)?;
    let mut out = Vec::new();
    while let Some(row) = rows.next().map_err(sql)? {
        let mut record = Facts::new();
        for (i, key) in row.as_ref().column_names().iter().enumerate() {
            let v = match row.get_ref(i).map_err(sql)? {
                ValueRef::Null => Value::Null,
                ValueRef::Integer(n) => json!(n),
                ValueRef::Real(n) if n.is_finite() => json!(n),
                ValueRef::Text(_) => json!(row.get::<_, String>(i).map_err(sql)?),
                _ => return Err(fail("unsupported profile snapshot value")),
            };
            record.insert((*key).into(), v);
        }
        out.push(record);
    }
    Ok(out)
}
fn insert(db: &Connection, table: &str, row: &Facts) -> AdminResult<()> {
    let mut columns = Vec::new();
    let mut values = Vec::new();
    for field in fetch(db, "SELECT name FROM pragma_table_info(?)", [table])? {
        let key = string(&field, "name")?;
        if table == "messages" && matches!(key, "id" | "display_order") {
            continue;
        }
        let Some(value) = row.get(key) else { continue };
        columns.push(format!("\"{}\"", key.replace('"', "\"\"")));
        values.push(match value {
            Value::Null => Cell::Null,
            Value::String(s) => Cell::Text(s.clone()),
            Value::Bool(b) => Cell::Integer(i64::from(*b)),
            Value::Number(n) if n.is_i64() => Cell::Integer(n.as_i64().unwrap()),
            Value::Number(n) if n.is_f64() => Cell::Real(n.as_f64().unwrap()),
            _ => return Err(fail("invalid snapshot field")),
        });
    }
    if columns.is_empty() {
        return Err(fail("incompatible destination schema"));
    }
    db.execute(
        &format!(
            "INSERT INTO {table} ({}) VALUES ({})",
            columns.join(","),
            vec!["?"; values.len()].join(",")
        ),
        params_from_iter(values),
    )
    .map_err(sql)?;
    Ok(())
}
fn string<'a>(v: &'a Facts, key: &str) -> AdminResult<&'a str> {
    v.get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| fail(format!("missing {key}")))
}
fn profile(row: &Facts, key: &str) -> Option<String> {
    row.get(key)?
        .as_str()
        .and_then(session_key_profile)
        .map(str::to_owned)
}
fn namespace(name: &str) -> AdminResult<String> {
    if name.trim().is_empty() || name.contains(':') {
        return Err(fail("invalid profile"));
    }
    Ok(format!(
        "agent:{}:",
        match name {
            "default" => "main",
            "main" => "main~",
            other => other,
        }
    ))
}
const OLD: &str = "agent:main:";
fn rewrite(v: &mut Value, key: &str, ns: &str, routes: &mut BTreeSet<String>) {
    if let Some(old) = v[key].as_str() {
        if let Some(tail) = old.strip_prefix(OLD) {
            routes.insert(old.to_owned());
            v[key] = json!(format!("{ns}{tail}"));
        }
    }
}
fn patch_origin(v: &mut Value, name: &str) {
    if v.is_object() {
        v["profile"] = json!(name);
    }
}
fn patch_entry(v: &mut Value, ns: &str, name: &str, routes: &mut BTreeSet<String>) {
    rewrite(v, "session_key", ns, routes);
    if let Some(origin) = v.get_mut("origin") {
        patch_origin(origin, name);
    }
}
fn change(raw: &str, op: impl FnOnce(&mut Value)) -> String {
    let Ok(mut v) = serde_json::from_str::<Value>(raw) else {
        return raw.to_owned();
    };
    if !v.is_object() {
        return raw.to_owned();
    }
    let original = v.clone();
    op(&mut v);
    if v == original {
        raw.to_owned()
    } else {
        v.to_string()
    }
}
impl ProfileRepairAdmin for SQLiteProfileRepairAdmin {
    fn find_crossed_profile_sessions(
        &self,
        owner: &str,
    ) -> AdminResult<BTreeMap<String, Vec<Facts>>> {
        let mut out: BTreeMap<String, Vec<Facts>> = ["mislabelled", "foreign", "crossed_parents"]
            .into_iter()
            .map(|k| (k.to_owned(), vec![]))
            .collect();
        if !self.path().try_exists().map_err(io_error)? {
            return Ok(out);
        }
        let db = self.reader()?;
        for r in fetch(&db,"SELECT s.id,s.session_key,s.profile_name,s.parent_session_id,s.row_count AS message_count,p.session_key AS parent_session_key FROM sessions s LEFT JOIN sessions p ON p.id=s.parent_session_id WHERE s.session_key LIKE 'agent:%' ORDER BY s.started_at,s.id",[])?{
            let Some(key)=profile(&r,"session_key") else{continue};
            let id=string(&r,"id")?;
            if let Some(label)=r["profile_name"].as_str().map(str::trim).filter(|s|!s.is_empty()&&*s!=key.as_str()){
                out.get_mut("mislabelled").unwrap().push(facts(json!({"id":id,"session_key":r["session_key"],"profile_name":label,"key_profile":key})));
            }
            if key!=owner{
                let locked=ledgered(&db,id)?;
                out.get_mut("foreign").unwrap().push(facts(json!({"id":id,"session_key":r["session_key"],"key_profile":key,"message_count":r["message_count"],"parent_session_id":r["parent_session_id"],"ledgered":locked})));
            }
            if let Some(parent)=profile(&r,"parent_session_key").filter(|p|p!=&key){
                out.get_mut("crossed_parents").unwrap().push(facts(json!({"id":id,"key_profile":key,"parent_session_id":r["parent_session_id"],"parent_profile":parent})));
            }
        }
        Ok(out)
    }
    fn list_gateway_routing_rows(&self) -> AdminResult<Vec<Facts>> {
        if !self.path().try_exists().map_err(io_error)? {
            return Ok(vec![]);
        }
        let db = self.reader()?;
        if !exists(&db, "gateway_routing")? {
            return Ok(vec![]);
        }
        fetch(&db,"SELECT scope,session_key,entry_json,updated_at FROM gateway_routing ORDER BY scope,session_key",[])
    }
    fn gateway_routing_row(&self, scope: &str, keys: &[String]) -> AdminResult<Option<Facts>> {
        let rows = self.list_gateway_routing_rows()?;
        Ok(keys.iter().find_map(|k| {
            rows.iter()
                .find(|r| r["scope"] == scope && r["session_key"] == k.as_str())
                .cloned()
        }))
    }
    fn stale_legacy_receipt_ids(&self, name: &str) -> AdminResult<Vec<String>> {
        if !self.path().try_exists().map_err(io_error)? {
            return Ok(vec![]);
        }
        let db = self.reader()?;
        let mut ids = BTreeSet::new();
        for r in fetch(&db,"SELECT s.id,m.value FROM state_meta m JOIN sessions s ON m.key IN (?1||s.id,?2||s.id) WHERE substr(s.session_key,1,length(?3))=?3",params![POLICY_PREFIX,API_BINDING_PREFIX,namespace(name)?])?{
            let v=serde_json::from_str::<Value>(string(&r,"value")?).unwrap_or_default();
            if v["route"].as_str().is_some_and(|s|s.starts_with(OLD)){ids.insert(string(&r,"id")?.to_owned());}
        }
        Ok(ids.into_iter().collect())
    }
    fn count_messages_all(&self, id: &str) -> AdminResult<u64> {
        if !self.path().try_exists().map_err(io_error)? {
            return Ok(0);
        }
        self.reader()?
            .query_row(
                "SELECT count(*) FROM messages WHERE session_id=?",
                [id],
                |r| r.get(0),
            )
            .map_err(sql)
    }
    fn relabel_sessions_to_key_profile(&mut self, ids: &[String]) -> AdminResult<u64> {
        write(self, |db| {
            let mut n = 0;
            for id in ids {
                for r in fetch(db, "SELECT session_key FROM sessions WHERE id=?", [id])? {
                    if let Some(label) = profile(&r, "session_key") {
                        n+=db.execute("UPDATE sessions SET profile_name=?1 WHERE id=?2 AND profile_name IS NOT ?1",params![label,id]).map_err(sql)?;
                    }
                }
            }
            Ok(n as u64)
        })
    }
    fn sever_crossed_parents(&mut self, ids: &[String]) -> AdminResult<u64> {
        write(self, |db| {
            let mut n = 0;
            for id in ids {
                for r in fetch(db,"SELECT s.session_key,p.session_key AS parent_key FROM sessions s JOIN sessions p ON p.id=s.parent_session_id WHERE s.id=?",[id])?{
                    if matches!((profile(&r,"session_key"),profile(&r,"parent_key")),(Some(a),Some(b)) if a!=b){
                        n+=db.execute("UPDATE sessions SET parent_session_id=NULL WHERE id=?",[id]).map_err(sql)?;
                    }
                }
            }
            Ok(n as u64)
        })
    }
    fn export_session_for_move(&self, id: &str) -> AdminResult<Option<Facts>> {
        if !self.path().try_exists().map_err(io_error)? {
            return Ok(None);
        }
        let mut conn = self.reader()?;
        let db = conn.transaction().map_err(sql)?;
        let Some(s) = fetch(&db, "SELECT * FROM sessions WHERE id=?", [id])?.pop() else {
            return Ok(None);
        };
        if ledgered(&db, id)? {
            return Err(fail("session has durable execution history"));
        }
        let stored = |k: &str| -> AdminResult<Option<String>> {
            let Some(hash) = s.get(k).and_then(Value::as_str) else {
                return Ok(None);
            };
            db.query_row(
                "SELECT prompt FROM system_prompts WHERE hash=?",
                [hash],
                |r| r.get(0),
            )
            .optional()
            .map_err(sql)
        };
        let prompt = stored("system_prompt_hash")?;
        let pin = stored("tool_names")?;
        let messages = fetch(
            &db,
            "SELECT * FROM messages WHERE session_id=? ORDER BY seq",
            [id],
        )?;
        let usage = if exists(&db, "session_model_usage")? {
            fetch(
                &db,
                "SELECT * FROM session_model_usage WHERE session_id=?",
                [id],
            )?
        } else {
            vec![]
        };
        Ok(Some(facts(
            json!({"session":s,"system_prompt":prompt,"tool_pin":pin,"messages":messages,"usage":usage}),
        )))
    }
    fn import_moved_session(&mut self, payload: &Facts, name: &str) -> AdminResult<MoveOutcome> {
        let mut s = payload
            .get("session")
            .and_then(Value::as_object)
            .cloned()
            .ok_or_else(|| fail("missing session"))?;
        let id = string(&s, "id")?.to_owned();
        write(self, |db| {
            if present(db, &id)? {
                return Ok(MoveOutcome::Present);
            }
            s.insert("profile_name".into(), json!(name));
            if let Some(parent) = s.get("parent_session_id").and_then(Value::as_str) {
                if !present(db, parent)? {
                    s.insert("parent_session_id".into(), Value::Null);
                }
            }
            if let Some(title) = s.get("title").and_then(Value::as_str) {
                if db
                    .query_row(
                        "SELECT EXISTS(SELECT 1 FROM sessions WHERE title=?)",
                        [title],
                        |r| r.get::<_, bool>(0),
                    )
                    .map_err(sql)?
                {
                    let suffix = format!(
                        " ({})",
                        id.chars()
                            .skip(id.chars().count().saturating_sub(12))
                            .collect::<String>()
                    );
                    let unique = title
                        .chars()
                        .take(100 - suffix.chars().count())
                        .collect::<String>()
                        + &suffix;
                    s.insert("title".into(), json!(unique));
                }
            }
            for (key, field) in [
                ("system_prompt_hash", "system_prompt"),
                ("tool_names", "tool_pin"),
            ] {
                if let Some(content) = payload.get(field).and_then(Value::as_str) {
                    let hash = string(&s, key)?;
                    db.execute("INSERT INTO system_prompts(hash,prompt) VALUES(?,?) ON CONFLICT(hash) DO NOTHING",[hash,content]).map_err(sql)?;
                    if db
                        .query_row(
                            "SELECT prompt FROM system_prompts WHERE hash=?",
                            [hash],
                            |r| r.get::<_, String>(0),
                        )
                        .map_err(sql)?
                        != content
                    {
                        return Err(fail("prompt conflict"));
                    }
                }
            }
            let msgs = payload
                .get("messages")
                .and_then(Value::as_array)
                .ok_or_else(|| fail("missing snapshot messages"))?;
            if s.get("row_count").and_then(Value::as_u64) != Some(msgs.len() as u64) {
                return Err(fail("incomplete transcript snapshot"));
            }
            insert(db, "sessions", &s)?;
            for (k, table) in [("messages", "messages"), ("usage", "session_model_usage")] {
                for v in payload
                    .get(k)
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                {
                    let mut row = v
                        .as_object()
                        .cloned()
                        .ok_or_else(|| fail("invalid snapshot row"))?;
                    row.insert("session_id".into(), json!(id));
                    insert(db, table, &row)?;
                }
            }
            Ok(MoveOutcome::Imported)
        })
    }
    fn delete_moved_session(&mut self, id: &str) -> AdminResult<bool> {
        write(self, |db| {
            if !present(db, id)? {
                return Ok(false);
            }
            if ledgered(db, id)? {
                return Err(fail("session has durable execution history"));
            }
            db.execute(
                "UPDATE sessions SET parent_session_id=NULL WHERE parent_session_id=?",
                [id],
            )
            .map_err(sql)?;
            db.execute("DELETE FROM messages WHERE session_id=?", [id])
                .map_err(sql)?;
            if exists(db, "session_model_usage")? {
                db.execute("DELETE FROM session_model_usage WHERE session_id=?", [id])
                    .map_err(sql)?;
            }
            db.execute("DELETE FROM sessions WHERE id=?", [id])
                .map_err(sql)?;
            db.execute("DELETE FROM system_prompts WHERE NOT EXISTS(SELECT 1 FROM sessions WHERE system_prompt_hash=system_prompts.hash OR tool_names=system_prompts.hash)",[]).map_err(sql)?;
            Ok(true)
        })
    }
    fn rekey_legacy_main_sessions(&mut self, ids: &[String], name: &str) -> AdminResult<u64> {
        let ns = namespace(name)?;
        write(self, |db| {
            let mut routes = BTreeSet::new();
            let mut changed = 0u64;
            for id in ids {
                routes.insert(format!("{OLD}local:dm:{id}"));
                for r in fetch(
                    db,
                    "SELECT session_key,origin_json FROM sessions WHERE id=?",
                    [id],
                )? {
                    let Some(key) = r["session_key"].as_str() else {
                        continue;
                    };
                    let origin = r["origin_json"]
                        .as_str()
                        .map(|raw| change(raw, |v| patch_origin(v, name)));
                    if let Some(tail) = key.strip_prefix(OLD) {
                        routes.insert(key.to_owned());
                        changed+=db.execute("UPDATE sessions SET session_key=?,profile_name=?,origin_json=? WHERE id=?",params![format!("{ns}{tail}"),name,origin,id]).map_err(sql)? as u64;
                    } else if key.starts_with(&ns) && origin.as_deref() != r["origin_json"].as_str()
                    {
                        db.execute(
                            "UPDATE sessions SET origin_json=? WHERE id=?",
                            params![origin, id],
                        )
                        .map_err(sql)?;
                    }
                }
                for prefix in [API_BINDING_PREFIX, POLICY_PREFIX] {
                    let k = format!("{prefix}{id}");
                    if let Some(raw) = db
                        .query_row("SELECT value FROM state_meta WHERE key=?", [&k], |r| {
                            r.get::<_, String>(0)
                        })
                        .optional()
                        .map_err(sql)?
                    {
                        let new = change(&raw, |v| {
                            rewrite(v, "route", &ns, &mut routes);
                            if let Some(entry) = v.get_mut("entry") {
                                patch_entry(entry, &ns, name, &mut routes);
                            }
                        });
                        if raw != new {
                            db.execute("UPDATE state_meta SET value=? WHERE key=?", [new, k])
                                .map_err(sql)?;
                        }
                    }
                }
            }
            if exists(db, "gateway_routing")? {
                for route in routes {
                    let Some(tail) = route.strip_prefix(OLD) else {
                        continue;
                    };
                    let key = format!("{ns}{tail}");
                    for r in fetch(
                        db,
                        "SELECT scope,entry_json FROM gateway_routing WHERE session_key=?",
                        [&route],
                    )? {
                        let scope = string(&r, "scope")?;
                        let entry = r["entry_json"].as_str().map(|raw| {
                            change(raw, |v| patch_entry(v, &ns, name, &mut BTreeSet::new()))
                        });
                        if route!=key && db.query_row("SELECT EXISTS(SELECT 1 FROM gateway_routing WHERE scope=? AND session_key=?)",params![scope,key],|r|r.get::<_,bool>(0)).map_err(sql)?{
                            db.execute("DELETE FROM gateway_routing WHERE scope=? AND session_key=?",params![scope,route]).map_err(sql)?;
                        }else{
                            db.execute("UPDATE gateway_routing SET session_key=?,entry_json=? WHERE scope=? AND session_key=?",params![key,entry,scope,route]).map_err(sql)?;
                        }
                    }
                }
            }
            Ok(changed)
        })
    }
    fn delete_gateway_routing_rows(&mut self, rows: &[(String, String)]) -> AdminResult<u64> {
        write(self, |db| {
            if !exists(db, "gateway_routing")? {
                return Ok(0);
            }
            let mut n = 0;
            for (scope, key) in rows {
                n += db
                    .execute(
                        "DELETE FROM gateway_routing WHERE scope=? AND session_key=?",
                        params![scope, key],
                    )
                    .map_err(sql)?;
            }
            Ok(n as u64)
        })
    }
    fn insert_gateway_routing_rows_if_absent(&mut self, rows: &[RoutingRow]) -> AdminResult<u64> {
        write(self, |db| {
            db.execute_batch("CREATE TABLE IF NOT EXISTS gateway_routing(scope TEXT NOT NULL,session_key TEXT NOT NULL,entry_json TEXT NOT NULL,updated_at REAL NOT NULL,PRIMARY KEY(scope,session_key));").map_err(sql)?;
            let mut n = 0;
            for (scope, key, entry, updated) in rows {
                n+=db.execute("INSERT INTO gateway_routing(scope,session_key,entry_json,updated_at) VALUES(?,?,?,?) ON CONFLICT(scope,session_key) DO NOTHING",params![scope,key,entry,updated]).map_err(sql)?;
            }
            Ok(n as u64)
        })
    }
    fn key_profiles_for_chat(
        &self,
        platform: &str,
        chat_id: &str,
    ) -> AdminResult<BTreeSet<String>> {
        if !self.path().try_exists().map_err(io_error)? {
            return Ok(BTreeSet::new());
        }
        Ok(fetch(
            &self.reader()?,
            "SELECT DISTINCT session_key FROM sessions WHERE source=? AND chat_id=?",
            [platform, chat_id],
        )?
        .iter()
        .filter_map(|r| profile(r, "session_key"))
        .collect())
    }
}

crate::native::inputs::fields! {
    Payload {
        messages || [],
        origin,
        profile,
        system_prompt,
        tool_pin,
        usage || [],
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        origin,
    }
    Session {
        parent_session_id,
        title,
        tool_names || "",
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Receipt {
        entry,
        route,
    }
}

crate::native::inputs::required! {
    Found {
        crossed_parents,
        foreign,
        mislabelled,
    }
    Payload {
        session,
    }
    Row {
        chat_id,
        parent_session_key,
        profile_name,
        session_key,
        thread_id,
    }
    Session {
        id,
        system_prompt_hash,
        tool_names,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Tables {
        session_admissions ["session_admissions"],
        worker_executions ["worker_executions"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Entry {
        session_key,
    }
    Origin {
        profile,
    }
    Payload {
        session_key,
    }
}

crate::native::inputs::assign! {
    Entry {
        set_session_key ["session_key"],
    }
    Origin {
        set_profile ["profile"],
    }
    Payload {
        set_profile ["profile"],
        set_session_key ["session_key"],
    }
    Receipt {
        set_route ["route"],
    }
    Session {
        set_parent_session_id ["parent_session_id"] => null,
        set_profile_name ["profile_name"],
        set_system_prompt_hash ["system_prompt_hash"],
        set_title ["title"],
        set_tool_names ["tool_names"],
    }
}

crate::native::inputs::checks! {
    Payload {
        tool_pin_is_not_null ["tool_pin"] ne => null,
    }
}
