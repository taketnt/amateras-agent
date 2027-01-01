//! Atomic profile moves and routing cleanup on a single bound SQLite database.
use crate::persistence::{
    conversation::messages::CONTENT_JSON_PREFIX,
    core::{context::ProfileScope, errors::PersistenceError as Error, io_guard::check_storage_io},
    housekeeping::profile_identity::{
        profile_namespace, rehome_text, ProfileIdentityCollision, ProfileIdentityRepository,
        ProfilePurgeCounts, ProfileRekeyCounts, RekeyError,
    },
};
use rusqlite::{params, Connection, OptionalExtension, Transaction, TransactionBehavior};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write,
    time::{SystemTime, UNIX_EPOCH},
};

const API_BINDING_PREFIX: &str = "gateway.api.binding.v1.";
const POLICY_PREFIX: &str = "gateway.local_policy.v1:";
const CONFIG_PREFIX: &str = "profile-config-v1:";

use crate::persistence::sqlite::_backend::translate;

fn columns(db: &Connection, table: &str) -> rusqlite::Result<BTreeSet<String>> {
    let mut stmt = db.prepare("SELECT name FROM pragma_table_info(?1)")?;
    let rows = stmt.query_map([table], |row| row.get(0))?;
    rows.collect()
}

/// Preserve ASCII-escaped structured messages and sorted credential reference JSON.
fn ascii_json(v: &Value) -> String {
    let mut out = String::new();
    let mut quoted = false;
    let mut escaped = false;
    for c in v.to_string().chars() {
        if !(' '..='~').contains(&c) {
            for unit in c.encode_utf16(&mut [0; 2]) {
                write!(out, "\\u{unit:04x}").unwrap();
            }
        } else {
            out.push(c);
            if c == '"' && !escaped {
                quoted = !quoted;
            }
            if !quoted && matches!(c, ',' | ':') {
                out.push(' ');
            }
        }
        escaped = !escaped && c == '\\';
    }
    out
}

fn move_key(value: &mut Value, old_ns: &str, new_ns: &str) -> bool {
    let Some(suffix) = value.as_str().and_then(|key| key.strip_prefix(old_ns)) else {
        return false;
    };
    *value = format!("{new_ns}{suffix}").into();
    true
}

fn move_profile(obj: &mut Value, old: &str, new: &str) -> bool {
    if obj.get("profile").and_then(Value::as_str) != Some(old) {
        return false;
    }
    obj["profile"] = new.into();
    true
}

struct Rename<'a> {
    old: &'a str,
    new: &'a str,
    old_ns: String,
    new_ns: String,
}
impl Rename<'_> {
    fn entry(&self, obj: &mut Value) -> bool {
        let key = obj
            .get_mut("session_key")
            .is_some_and(|v| move_key(v, &self.old_ns, &self.new_ns));
        let origin = obj
            .get_mut("origin")
            .is_some_and(|v| move_profile(v, self.old, self.new));
        key || origin
    }
    fn receipt(&self, obj: &mut Value) -> bool {
        let route = obj
            .get_mut("route")
            .is_some_and(|v| move_key(v, &self.old_ns, &self.new_ns));
        let entry = obj.get_mut("entry").is_some_and(|v| self.entry(v));
        route || entry
    }
}

fn rebind_config(obj: &mut Value, homes: &[(&str, &str)]) -> bool {
    let Some(reference) = obj.pointer_mut("/policy/config_secret_ref") else {
        return false;
    };
    let Some(raw) = reference
        .as_str()
        .and_then(|v| v.strip_prefix(CONFIG_PREFIX))
    else {
        return false;
    };
    let Ok(mut source) = serde_json::from_str::<Value>(raw) else {
        return false;
    };
    for &(old, new) in homes {
        if source["home"] == old && source["profile"] == old {
            source["home"] = new.into();
            source["profile"] = new.into();
            *reference = format!("{CONFIG_PREFIX}{}", ascii_json(&source)).into();
            return true;
        }
    }
    false
}

fn receipts(
    db: &Connection,
    prefix: &str,
    rename: Option<&Rename<'_>>,
    homes: &[(&str, &str)],
) -> rusqlite::Result<u64> {
    let mut stmt = db.prepare("SELECT key,value FROM state_meta WHERE key GLOB ?")?;
    let rows = stmt
        .query_map([format!("{prefix}*")], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, rusqlite::types::Value>(1)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut count = 0;
    for (key, raw) in rows {
        let rusqlite::types::Value::Text(raw) = raw else {
            continue;
        };
        let Ok(mut obj) = serde_json::from_str::<Value>(&raw) else {
            continue;
        };
        let moved = rename.is_some_and(|r| r.receipt(&mut obj));
        let rebound = !homes.is_empty() && rebind_config(&mut obj, homes);
        if moved || rebound {
            count += db.execute(
                "UPDATE state_meta SET value=? WHERE key=?",
                params![obj.to_string(), key],
            )? as u64;
        }
    }
    Ok(count)
}

fn rewrite_strings(value: &mut Value, pairs: &[(&str, &str)]) -> bool {
    let mut changed = false;
    match value {
        Value::String(s) => {
            let new = rehome_text(s, pairs);
            if new != *s {
                *s = new;
                changed = true;
            }
        }
        Value::Array(a) => {
            for v in a {
                changed |= rewrite_strings(v, pairs)
            }
        }
        Value::Object(o) => {
            for v in o.values_mut() {
                changed |= rewrite_strings(v, pairs)
            }
        }
        _ => {}
    }
    changed
}
fn rehomed(raw: &str, pairs: &[(&str, &str)]) -> Option<String> {
    if let Some(mut value) = raw
        .strip_prefix(CONTENT_JSON_PREFIX)
        .and_then(|s| serde_json::from_str::<Value>(s).ok())
    {
        return rewrite_strings(&mut value, pairs)
            .then(|| format!("{CONTENT_JSON_PREFIX}{}", ascii_json(&value)));
    }
    let moved = rehome_text(raw, pairs);
    (moved != raw).then_some(moved)
}

fn rehome_messages(db: &Connection, pairs: &[(&str, &str)]) -> rusqlite::Result<u64> {
    let columns = columns(db, "messages")?;
    let present = ["content", "api_content"]
        .into_iter()
        .filter(|c| columns.contains(*c))
        .collect::<Vec<_>>();
    if present.is_empty() {
        return Ok(0);
    }
    let mut forms = BTreeSet::new();
    for &(old, _) in pairs {
        forms.insert(old.to_owned());
        let v = Value::from(old);
        for form in [ascii_json(&v), v.to_string()] {
            forms.insert(form[1..form.len() - 1].into());
        }
    }
    let mut shortest = Vec::<String>::new();
    for form in forms {
        if !shortest.last().is_some_and(|s| form.starts_with(s)) {
            shortest.push(form)
        }
    }
    let mut filter = Vec::new();
    let mut args = Vec::new();
    for col in &present {
        for form in &shortest {
            filter.push(format!("instr({col},?)>0"));
            args.push(form);
        }
    }
    // Avoid SQLite expression-depth and parameter limits for large transfers.
    let condition = if filter.len() < 900 {
        filter.join(" OR ")
    } else {
        args.clear();
        "1".into()
    };
    let mut stmt = db.prepare(&format!(
        "SELECT id,{} FROM messages WHERE {condition}",
        present.join(",")
    ))?;
    let mut rows = stmt.query(rusqlite::params_from_iter(args))?;
    let mut updates = Vec::new();
    while let Some(row) = rows.next()? {
        let mut moved = Vec::new();
        for (i, col) in present.iter().enumerate() {
            if let Ok(text) = row.get_ref(i + 1)?.as_str() {
                if let Some(next) = rehomed(text, pairs) {
                    moved.push((*col, next))
                }
            }
        }
        if !moved.is_empty() {
            updates.push((row.get::<_, i64>(0)?, moved));
        }
    }
    let count = updates.len() as u64;
    for (id, changes) in updates {
        let sets = changes
            .iter()
            .map(|(c, _)| format!("{c}=?"))
            .collect::<Vec<_>>()
            .join(",");
        let args = changes
            .into_iter()
            .map(|(_, s)| rusqlite::types::Value::Text(s))
            .chain(std::iter::once(id.into()));
        db.execute(
            &format!("UPDATE messages SET {sets} WHERE id=?"),
            rusqlite::params_from_iter(args),
        )?;
    }
    Ok(count)
}

pub struct SQLiteProfileIdentityRepository<'a> {
    db: &'a mut Connection,
    scope: &'a ProfileScope,
    read_only: bool,
}
impl<'a> SQLiteProfileIdentityRepository<'a> {
    pub fn new(db: &'a mut Connection, scope: &'a ProfileScope, read_only: bool) -> Self {
        Self {
            db,
            scope,
            read_only,
        }
    }
    fn write(&mut self) -> Result<Transaction<'_>, Error> {
        if self.read_only {
            return Err(Error::PermanentStoreError(
                "read-only profile identity".into(),
            ));
        }
        check_storage_io("write profile identity").map_err(Error::PermanentStoreError)?;
        self.db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(translate)
    }
}

fn rename_rows(
    db: &Connection,
    r: &Rename<'_>,
    homes: &[(&str, &str)],
) -> rusqlite::Result<ProfileRekeyCounts> {
    let mut counts=ProfileRekeyCounts{
        sessions_profile_name:Some(db.execute("UPDATE sessions SET profile_name=? WHERE profile_name=?",[r.new,r.old])? as u64),
        gateway_heartbeats_profile:Some(db.execute("UPDATE gateway_heartbeats SET profile=? WHERE profile=?",[r.new,r.old])? as u64),
        sessions_session_key:Some(db.execute("UPDATE sessions SET session_key=?1||substr(session_key,length(?2)+1) WHERE substr(session_key,1,length(?2))=?2",[&r.new_ns,&r.old_ns])? as u64),
        ..Default::default()
    };
    let mut stmt =
        db.prepare("SELECT id,origin_json FROM sessions WHERE typeof(origin_json)='text'")?;
    let origins = stmt
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut count = 0;
    for (id, raw) in origins {
        let Ok(mut obj) = serde_json::from_str::<Value>(&raw) else {
            continue;
        };
        if move_profile(&mut obj, r.old, r.new) {
            count += db.execute(
                "UPDATE sessions SET origin_json=? WHERE id=?",
                params![obj.to_string(), id],
            )? as u64;
        }
    }
    counts.sessions_origin_json = Some(count);
    let ledger = columns(db, "delivery_obligations")?;
    if ledger.contains("adapter_profile") {
        counts.delivery_obligations_adapter_profile = Some(db.execute(
            "UPDATE delivery_obligations SET adapter_profile=? WHERE adapter_profile=?",
            [r.new, r.old],
        )? as u64);
    }
    if ledger.contains("session_key") {
        counts.delivery_obligations_session_key=Some(db.execute("UPDATE delivery_obligations SET session_key=?1||substr(session_key,length(?2)+1) WHERE substr(session_key,1,length(?2))=?2",[&r.new_ns,&r.old_ns])? as u64);
    }
    let mut stmt=db.prepare("SELECT rowid,session_key,entry_json FROM gateway_routing WHERE substr(session_key,1,length(?1))=?1")?;
    let routing = stmt
        .query_map([&r.old_ns], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, rusqlite::types::Value>(2)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    counts.gateway_routing = Some(routing.len() as u64);
    for (rowid, key, mut raw) in routing {
        if let rusqlite::types::Value::Text(text) = &mut raw {
            if let Ok(mut obj) = serde_json::from_str::<Value>(text) {
                if r.entry(&mut obj) {
                    *text = obj.to_string();
                }
            }
        }
        let key = key.replacen(&r.old_ns, &r.new_ns, 1);
        db.execute(
            "UPDATE gateway_routing SET session_key=?,entry_json=? WHERE rowid=?",
            params![key, raw, rowid],
        )?;
    }
    counts.api_binding_receipts = Some(receipts(db, API_BINDING_PREFIX, Some(r), &[])?);
    counts.local_policy_receipts = Some(receipts(db, POLICY_PREFIX, Some(r), homes)?);
    Ok(counts)
}

fn pairs(mapping: &BTreeMap<String, String>) -> Vec<(&str, &str)> {
    mapping
        .iter()
        .filter(|(a, b)| !a.is_empty() && !b.is_empty() && a != b)
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect()
}

impl ProfileIdentityRepository for SQLiteProfileIdentityRepository<'_> {
    fn rekey_profile(
        &mut self,
        old_name: &str,
        new_name: &str,
    ) -> Result<ProfileRekeyCounts, RekeyError> {
        let (old, new) = (old_name.trim(), new_name.trim());
        if old.is_empty() || new.is_empty() || old == new {
            return Ok(ProfileRekeyCounts::default());
        }
        let r = Rename {
            old,
            new,
            old_ns: profile_namespace(old),
            new_ns: profile_namespace(new),
        };
        let home = self.scope.profile_dir();
        let departed = home.with_file_name(old);
        let homes = if home.file_name().and_then(|s| s.to_str()) == Some(new)
            && std::path::Path::new(old)
                .file_name()
                .and_then(|s| s.to_str())
                == Some(old)
        {
            departed
                .to_str()
                .zip(home.to_str())
                .into_iter()
                .collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        let tx = self.write()?;
        let collision = tx
            .query_row(
                "SELECT src.scope,dst.session_key FROM gateway_routing src
             JOIN gateway_routing dst ON src.scope=dst.scope
             AND dst.session_key=?1||substr(src.session_key,length(?2)+1)
             WHERE substr(src.session_key,1,length(?2))=?2 LIMIT 1",
                [&r.new_ns, &r.old_ns],
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
            )
            .optional()
            .map_err(translate)?;
        if let Some((scope, key)) = collision {
            return Err(RekeyError::Collision(ProfileIdentityCollision {
                new_name: new.into(),
                message: format!("profile routing collision in scope '{scope}': '{key}'"),
            }));
        }
        let counts = rename_rows(&tx, &r, &homes).map_err(translate)?;
        tx.commit().map_err(translate)?;
        Ok(counts)
    }
    fn rehome_paths(
        &mut self,
        prefixes: &BTreeMap<String, String>,
        homes: Option<&BTreeMap<String, String>>,
    ) -> Result<u64, Error> {
        let replacements = pairs(prefixes);
        let moved = homes.map(pairs).unwrap_or_default();
        if replacements.is_empty() && moved.is_empty() {
            return Ok(0);
        }
        let tx = self.write()?;
        let mut count = 0;
        if !replacements.is_empty() {
            count += rehome_messages(&tx, &replacements).map_err(translate)?
        }
        if !moved.is_empty() {
            count += receipts(&tx, POLICY_PREFIX, None, &moved).map_err(translate)?
        }
        tx.commit().map_err(translate)?;
        Ok(count)
    }
    fn purge_profile(
        &mut self,
        profile: &str,
        routes_only: bool,
    ) -> Result<ProfilePurgeCounts, Error> {
        let name = profile.trim();
        let mut counts = ProfilePurgeCounts::default();
        if name.is_empty() {
            return Ok(counts);
        }
        let ns = profile_namespace(name);
        let tx = self.write()?;
        if columns(&tx, "gateway_routing")
            .map_err(translate)?
            .contains("session_key")
        {
            counts.gateway_routing = Some(
                tx.execute(
                    "DELETE FROM gateway_routing WHERE substr(session_key,1,length(?1))=?1",
                    [&ns],
                )
                .map_err(translate)? as u64,
            );
        }
        if !routes_only {
            if columns(&tx, "gateway_heartbeats")
                .map_err(translate)?
                .contains("profile")
            {
                counts.gateway_heartbeats = Some(
                    tx.execute("DELETE FROM gateway_heartbeats WHERE profile=?", [name])
                        .map_err(translate)? as u64,
                );
            }
            let ledger = columns(&tx, "delivery_obligations").map_err(translate)?;
            if ledger.contains("session_key") {
                let by_owner = if ledger.contains("adapter_profile") {
                    " OR adapter_profile=?3"
                } else {
                    ""
                };
                let sql=format!("UPDATE delivery_obligations SET state='abandoned',updated_at=?1 WHERE (substr(session_key,1,length(?2))=?2{by_owner}) AND state NOT IN ('delivered','abandoned')");
                let now = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_secs_f64();
                let n = if by_owner.is_empty() {
                    tx.execute(&sql, params![now, ns])
                } else {
                    tx.execute(&sql, params![now, ns, name])
                };
                counts.delivery_obligations = Some(n.map_err(translate)? as u64);
            }
        }
        tx.commit().map_err(translate)?;
        Ok(counts)
    }
}

crate::native::inputs::fields! {
    Payload {
        entry,
        policy,
        profile,
        route,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        origin,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Source {
        home,
        profile,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    BindingColumns {
        profile_name ["profile_name"],
        session_key ["session_key"],
    }
    Existing {
        delivery_obligations ["delivery_obligations"],
        gateway_heartbeats ["gateway_heartbeats"],
        gateway_routing ["gateway_routing"],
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
}

crate::native::inputs::assign! {
    Counts {
        set_api_binding_receipts ["api_binding_receipts"],
        set_delivery_obligations ["delivery_obligations"],
        set_delivery_obligations_adapter_profile ["delivery_obligations_adapter_profile"],
        set_delivery_obligations_session_key ["delivery_obligations_session_key"],
        set_gateway_heartbeats ["gateway_heartbeats"],
        set_gateway_heartbeats_profile ["gateway_heartbeats_profile"],
        set_gateway_routing ["gateway_routing"],
        set_local_policy_receipts ["local_policy_receipts"],
        set_sessions_origin_json ["sessions_origin_json"],
        set_sessions_profile_name ["sessions_profile_name"],
        set_sessions_session_key ["sessions_session_key"],
        set_telegram_dm_topic_bindings ["telegram_dm_topic_bindings"],
        set_telegram_dm_topic_bindings_session_key ["telegram_dm_topic_bindings_session_key"],
        set_telegram_dm_topic_mode ["telegram_dm_topic_mode"],
    }
    Entry {
        set_session_key ["session_key"],
    }
    Origin {
        set_profile ["profile"],
    }
    Payload {
        set_profile ["profile"],
        set_route ["route"],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn scope() -> ProfileScope {
        ProfileScope::from_canonical("/profiles/main".into(), "main").unwrap()
    }
    fn setup() -> Connection {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(r#"
            CREATE TABLE sessions(id TEXT PRIMARY KEY,profile_name TEXT,session_key TEXT,origin_json TEXT);
            CREATE TABLE gateway_routing(scope TEXT,session_key TEXT,entry_json TEXT, UNIQUE(scope,session_key));
            CREATE TABLE gateway_heartbeats(profile TEXT);
            CREATE TABLE state_meta(key TEXT PRIMARY KEY,value TEXT);
            CREATE TABLE messages(id INTEGER PRIMARY KEY,content TEXT,api_content TEXT);
            INSERT INTO sessions VALUES ('s','雪','agent:雪:chat','{"profile":"雪"}'),('s2','雪人','agent:雪人:chat','bad');
            INSERT INTO gateway_heartbeats VALUES ('雪');
            INSERT INTO gateway_routing VALUES ('one','agent:雪:chat','{"session_key":"agent:雪:chat","origin":{"profile":"雪"}}');
            INSERT INTO state_meta VALUES ('gateway.api.binding.v1.1','{"profile_id":"雪","route":"agent:雪:chat","entry":{"origin":{"profile":"雪"}}}');
            INSERT INTO state_meta VALUES ('gateway.local_policy.v1:bad','broken');
        "#).unwrap();
        db
    }
    fn read(db: &Connection, sql: &str) -> String {
        db.query_row(sql, [], |r| r.get(0)).unwrap()
    }
    fn policy(db: &Connection, home: &str) {
        let reference = format!(
            "{CONFIG_PREFIX}{}",
            json!({"home":home,"profile":home,"proof":"keep"})
        );
        let row = json!({"policy":{"config_secret_ref":reference},"route":"agent:雪:chat"});
        db.execute(
            "INSERT INTO state_meta VALUES('gateway.local_policy.v1:ok',?)",
            [row.to_string()],
        )
        .unwrap();
    }
    fn reference(db: &Connection) -> Value {
        let row: Value = serde_json::from_str(&read(
            db,
            "SELECT value FROM state_meta WHERE key='gateway.local_policy.v1:ok'",
        ))
        .unwrap();
        serde_json::from_str(
            row["policy"]["config_secret_ref"]
                .as_str()
                .unwrap()
                .strip_prefix(CONFIG_PREFIX)
                .unwrap(),
        )
        .unwrap()
    }
    #[test]
    fn scoped_rename_preserves_receipt_issuer_and_updates_config_reference() {
        let mut db = setup();
        db.execute(
            "INSERT INTO gateway_routing VALUES('other','agent:main~:chat','{}')",
            [],
        )
        .unwrap();
        policy(&db, "/profiles/雪");
        let scope = scope();
        let mut repo = SQLiteProfileIdentityRepository::new(&mut db, &scope, false);
        let changes = repo.rekey_profile(" 雪 ", " main ").unwrap();
        assert_eq!(changes.sessions_session_key, Some(1));
        assert_eq!(changes.delivery_obligations_session_key, None);
        assert_eq!(changes.api_binding_receipts, Some(1));
        assert_eq!(changes.local_policy_receipts, Some(1));
        assert!(repo
            .rekey_profile("雪", "main")
            .unwrap()
            .as_dict()
            .values()
            .all(|&n| n == 0));
        assert_eq!(
            read(&db, "SELECT session_key FROM sessions WHERE id='s'"),
            "agent:main~:chat"
        );
        assert_eq!(
            read(&db, "SELECT session_key FROM sessions WHERE id='s2'"),
            "agent:雪人:chat"
        );
        let api: Value = serde_json::from_str(&read(
            &db,
            "SELECT value FROM state_meta WHERE key='gateway.api.binding.v1.1'",
        ))
        .unwrap();
        assert_eq!(api["profile_id"], "雪");
        assert_eq!(api["entry"]["origin"]["profile"], "main");
        assert_eq!(api["route"], "agent:main~:chat");
        assert_eq!(
            reference(&db),
            json!({"home":"/profiles/main","profile":"/profiles/main","proof":"keep"})
        );
        let entry: Value = serde_json::from_str(&read(
            &db,
            "SELECT entry_json FROM gateway_routing WHERE scope='one'",
        ))
        .unwrap();
        assert_eq!(
            entry,
            json!({"origin":{"profile":"main"},"session_key":"agent:main~:chat"})
        );
    }
    #[test]
    fn collision_and_late_failure_do_not_commit_partial_rename() {
        let mut db = setup();
        db.execute(
            "INSERT INTO gateway_routing VALUES('one','agent:main~:chat','{}')",
            [],
        )
        .unwrap();
        let scope = scope();
        let mut repo = SQLiteProfileIdentityRepository::new(&mut db, &scope, false);
        assert!(matches!(
            repo.rekey_profile("雪", "main"),
            Err(RekeyError::Collision(_))
        ));
        db.execute_batch("DELETE FROM gateway_routing WHERE session_key='agent:main~:chat';DROP TABLE state_meta;").unwrap();
        let mut repo = SQLiteProfileIdentityRepository::new(&mut db, &scope, false);
        assert!(matches!(
            repo.rekey_profile("雪", "main"),
            Err(RekeyError::Store(_))
        ));
        assert_eq!(read(&db, "SELECT profile FROM gateway_heartbeats"), "雪");
        assert_eq!(
            read(&db, "SELECT session_key FROM gateway_routing"),
            "agent:雪:chat"
        );
    }
    #[test]
    fn purge_keeps_history_and_honors_routes_only() {
        let mut db = setup();
        db.execute_batch("CREATE TABLE delivery_obligations(session_key TEXT, adapter_profile TEXT, state TEXT,updated_at REAL);
            INSERT INTO delivery_obligations VALUES ('other','雪','pending',0),('agent:雪:chat','other','pending',0),('agent:雪:chat','雪','delivered',0);").unwrap();
        let scope = scope();
        let mut repo = SQLiteProfileIdentityRepository::new(&mut db, &scope, false);
        let routes = repo.purge_profile("雪", true).unwrap();
        assert_eq!(routes.gateway_routing, Some(1));
        assert!(routes.gateway_heartbeats.is_none() && routes.delivery_obligations.is_none());
        let all = repo.purge_profile("雪", false).unwrap();
        assert_eq!(all.delivery_obligations, Some(2));
        assert_eq!(all.gateway_heartbeats, Some(1));
        assert_eq!(
            repo.purge_profile("雪", false)
                .unwrap()
                .delivery_obligations,
            Some(0)
        );
        assert_eq!(
            read(
                &db,
                "SELECT state FROM delivery_obligations WHERE updated_at=0"
            ),
            "delivered"
        );
        assert_eq!(
            read(&db, "SELECT profile_name FROM sessions WHERE id='s'"),
            "雪"
        );
    }
    #[test]
    fn legacy_ledger_does_not_require_adapter_profile() {
        let mut db = setup();
        db.execute_batch(
            "CREATE TABLE delivery_obligations(session_key TEXT, state TEXT,updated_at REAL);
            INSERT INTO delivery_obligations VALUES ('agent:雪:chat','pending',0);",
        )
        .unwrap();
        let scope = scope();
        let mut repo = SQLiteProfileIdentityRepository::new(&mut db, &scope, false);
        let moved = repo.rekey_profile("雪", "main").unwrap();
        assert_eq!(moved.delivery_obligations_adapter_profile, None);
        assert_eq!(moved.delivery_obligations_session_key, Some(1));
        assert_eq!(
            repo.purge_profile("main", false)
                .unwrap()
                .delivery_obligations,
            Some(1)
        );
    }
    #[test]
    fn rehome_rewrites_both_copies_once_and_leaves_keys_untouched() {
        let mut db = setup();
        let structured = format!(
            "{CONTENT_JSON_PREFIX}{}",
            ascii_json(&json!([{"C:\\雪":"C:\\雪\\a.txt"}]))
        );
        db.execute(
            "INSERT INTO messages VALUES(1,?,?)",
            params![structured, "/old/media/a /mirror/old"],
        )
        .unwrap();
        policy(&db, "/old");
        let moved = BTreeMap::from([
            ("C:\\雪".into(), "/new".into()),
            ("/old".into(), "/new".into()),
            ("/old/media".into(), "/img".into()),
        ]);
        let scope = scope();
        let mut repo = SQLiteProfileIdentityRepository::new(&mut db, &scope, false);
        assert_eq!(repo.rehome_paths(&moved, Some(&moved)).unwrap(), 2);
        assert_eq!(repo.rehome_paths(&moved, Some(&moved)).unwrap(), 0);
        assert_eq!(
            read(&db, "SELECT api_content FROM messages"),
            "/img/a /mirror/old"
        );
        assert_eq!(reference(&db)["home"], "/new");
        let stored = read(&db, "SELECT content FROM messages");
        assert_eq!(
            serde_json::from_str::<Value>(stored.strip_prefix(CONTENT_JSON_PREFIX).unwrap())
                .unwrap(),
            json!([{"C:\\雪":"/new\\a.txt"}])
        );
    }
    #[test]
    fn read_only_allows_no_ops_but_rejects_writes() {
        let mut db = setup();
        let scope = scope();
        let mut repo = SQLiteProfileIdentityRepository::new(&mut db, &scope, true);
        assert!(repo
            .rekey_profile("雪", " 雪 ")
            .unwrap()
            .as_dict()
            .is_empty());
        assert!(repo.purge_profile(" ", false).unwrap().as_dict().is_empty());
        assert!(repo.rekey_profile("雪", "main").is_err());
        assert!(repo.purge_profile("雪", false).is_err());
    }
}
