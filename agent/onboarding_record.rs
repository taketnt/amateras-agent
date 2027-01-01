//! Serialized default-profile onboarding writes. Both the gateway record and
//! the compression tip's model_config are updated inside one transaction.
use crate::persistence::sqlite::conversation::_store::model_config::compression_tip_on;
use crate::session_rules::onboarding_flow::{self as flow, Event, Facts, Step};
use rusqlite::{
    params, Connection, Error, OptionalExtension, Result, Transaction, TransactionBehavior,
};
use serde_json::{json, Value};
use std::collections::HashSet;

pub const KEY: &str = "onboarding_run";
pub trait RunHooks {
    fn set_run(&mut self, active: bool, mark_profile_offered: bool) -> Result<()>;
    fn on_ended(&mut self, event: &Value);
}
fn ensure(db: &Connection) -> Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS gateway_onboarding(
        sid TEXT PRIMARY KEY REFERENCES sessions(id),record TEXT NOT NULL,updated REAL NOT NULL)",
    )
}
fn has_gateway(db: &Connection) -> Result<bool> {
    db.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='gateway_onboarding')",[],|r|r.get(0))
}
fn config(db: &Connection, sid: &str) -> Result<Option<Value>> {
    let raw:Option<Option<String>>=db.query_row("SELECT model_config FROM sessions WHERE id=? AND COALESCE(profile_name,'default')='default'",[sid],|r|r.get(0)).optional()?;
    let Some(raw) = raw else { return Ok(None) };
    let s = raw.as_deref().unwrap_or_default().trim();
    if s.is_empty() {
        return Ok(Some(json!({})));
    }
    let obj: Value = serde_json::from_str(s).map_err(|_| Error::InvalidQuery)?;
    if !obj.is_object() {
        return Err(Error::InvalidQuery);
    }
    Ok(Some(obj))
}
pub fn load(db: &Connection, sid: &str) -> Result<Option<Value>> {
    if sid.is_empty() {
        return Ok(None);
    }
    let Some(cfg) = config(db, sid)? else {
        return Ok(None);
    };
    if has_gateway(db)? {
        let raw: Option<String> = db
            .query_row(
                "SELECT record FROM gateway_onboarding WHERE sid=?",
                [sid],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(raw) = raw {
            let obj: Value = serde_json::from_str(&raw).map_err(|_| Error::InvalidQuery)?;
            if !obj.is_object() {
                return Err(Error::InvalidQuery);
            }
            return Ok(Some(obj));
        }
    }
    Ok(cfg.get(KEY).filter(|v| v.is_object()).cloned())
}
fn save(tx: &Transaction<'_>, sid: &str, record: &Value, now: f64) -> Result<()> {
    let mut cfg = config(tx, sid)?.ok_or(Error::QueryReturnedNoRows)?;
    cfg[KEY] = record.clone();
    if tx.execute(
        "UPDATE sessions SET model_config=? WHERE id=?",
        params![cfg.to_string(), sid],
    )? != 1
    {
        return Err(Error::QueryReturnedNoRows);
    }
    tx.execute(
        "INSERT INTO gateway_onboarding(sid,record,updated) VALUES(?,?,?)
        ON CONFLICT(sid) DO UPDATE SET record=excluded.record,updated=excluded.updated",
        params![sid, record.to_string(), now],
    )?;
    Ok(())
}
fn rows(db: &Connection) -> Result<Vec<String>> {
    let join = if has_gateway(db)? {
        "LEFT JOIN gateway_onboarding g ON g.sid=s.id"
    } else {
        "LEFT JOIN (SELECT NULL sid) g ON 0"
    };
    let mut stmt=db.prepare(&format!("SELECT s.id FROM sessions s {join}
        WHERE COALESCE(s.profile_name,'default')='default' AND
        (g.sid IS NOT NULL OR CASE WHEN json_valid(s.model_config) THEN json_type(s.model_config,'$.onboarding_run')='object' ELSE 0 END)
        ORDER BY s.started_at DESC,s.id DESC"))?;
    let result = stmt.query_map([], |r| r.get(0))?;
    result.collect()
}
pub fn run_tips(db: &Connection) -> Result<Vec<String>> {
    let mut seen = HashSet::new();
    let mut ids = Vec::new();
    for sid in rows(db)? {
        let tip = compression_tip_on(db, &sid)?;
        if config(db, &tip)?.is_some() && seen.insert(tip.clone()) {
            ids.push(tip)
        }
    }
    Ok(ids)
}
/// A gateway skip can land on an ancestor after rotation. An ended copy of
/// the same run always wins over an active snapshot.
pub fn load_tip(db: &Connection, sid: &str) -> Result<Option<Value>> {
    if config(db, sid)?.is_none() {
        return Ok(None);
    }
    let tip = compression_tip_on(db, sid)?;
    if config(db, &tip)?.is_none() {
        return Ok(None);
    }
    let mut current = load(db, &tip)?;
    for id in rows(db)? {
        if id == tip || compression_tip_on(db, &id)? != tip {
            continue;
        }
        let Some(older) = load(db, &id)? else {
            continue;
        };
        match current.as_ref() {
            None => current = Some(older),
            Some(r)
                if r["run_id"] == older["run_id"]
                    && flow::is_active(r)
                    && !flow::is_active(&older) =>
            {
                current = Some(older)
            }
            _ => {}
        }
    }
    Ok(current)
}
pub fn open_session_ids(db: &Connection) -> Result<Vec<String>> {
    let mut open = Vec::new();
    for sid in run_tips(db)? {
        if load_tip(db, &sid)?.as_ref().is_some_and(flow::is_active) {
            open.push(sid)
        }
    }
    Ok(open)
}
pub fn active_session_id(db: &Connection) -> Result<Option<String>> {
    Ok(open_session_ids(db)?.into_iter().next())
}
pub fn start(
    db: &mut Connection,
    sid: &str,
    facts: &Facts,
    now: f64,
    run_id: &str,
    hooks: &mut impl RunHooks,
) -> Result<Value> {
    if sid.is_empty() || run_id.is_empty() || !now.is_finite() {
        return Err(Error::InvalidQuery);
    }
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    ensure(&tx)?;
    let record = flow::new_record(facts, now, run_id);
    save(&tx, sid, &record, now)?;
    tx.commit()?;
    hooks.set_run(true, false)?;
    Ok(record)
}
fn announce(hooks: &mut impl RunHooks, sid: &str, record: &Value, outcome: &str) {
    hooks.on_ended(&json!({"run_id":record["run_id"].as_str().unwrap_or_default(),"stored_session_id":sid,"outcome":outcome}));
}
pub fn advance(
    db: &mut Connection,
    sid: &str,
    event: Event<'_>,
    now: f64,
    hooks: &mut impl RunHooks,
) -> Result<Step> {
    if sid.is_empty() || !now.is_finite() {
        return Err(Error::InvalidQuery);
    }
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    ensure(&tx)?;
    let tip = compression_tip_on(&tx, sid)?;
    let current = load_tip(&tx, sid)?.ok_or(Error::QueryReturnedNoRows)?;
    let facts = Facts::from_stored(&current["facts"]).ok_or(Error::InvalidQuery)?;
    let step = flow::apply(&current, event, &facts, now);
    let ended = !flow::is_active(&step.record);
    for ancestor in rows(&tx)? {
        if ancestor == tip || compression_tip_on(&tx, &ancestor)? != tip {
            continue;
        }
        if load(&tx, &ancestor)?.is_some_and(|r| r["run_id"] == current["run_id"]) {
            tx.execute("DELETE FROM gateway_onboarding WHERE sid=?", [&ancestor])?;
            {
                tx.execute("UPDATE sessions SET model_config=json_set(COALESCE(NULLIF(model_config,''),'{}'),'$.onboarding_run',json(?)) WHERE id=?",params![step.record.to_string(),ancestor])?;
            }
        }
    }
    save(&tx, &tip, &step.record, now)?;
    tx.commit()?;
    if flow::is_active(&current) && ended {
        announce(
            hooks,
            sid,
            &step.record,
            step.record["ended_by"].as_str().unwrap_or_default(),
        )
    }
    if ended && step.record["sessionless"] != true && active_session_id(db)?.is_none() {
        hooks.set_run(false, true)?
    }
    Ok(step)
}
/// The host performs an authorized deletion using this transaction. Refusal
/// rolls back every database write and restores the installation flag.
pub fn delete_chat(
    db: &mut Connection,
    sid: &str,
    now: f64,
    hooks: &mut impl RunHooks,
    delete: impl FnOnce(&Transaction<'_>) -> Result<bool>,
) -> Result<bool> {
    if sid.is_empty() || !now.is_finite() {
        return Err(Error::InvalidQuery);
    }
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    ensure(&tx)?;
    if config(&tx, sid)?.is_none() {
        return Ok(false);
    }
    let tip = compression_tip_on(&tx, sid)?;
    let current = load_tip(&tx, sid)?;
    let live = current
        .as_ref()
        .filter(|r| tip == sid && flow::is_active(r));
    let last = live.is_some() && open_session_ids(&tx)?.iter().all(|id| id == sid);
    if last {
        hooks.set_run(false, true)?
    }
    let result = (|| -> Result<bool> {
        if sid != tip && load(&tx, sid)?.is_some() && load(&tx, &tip)?.is_none() {
            if let Some(r) = current.as_ref() {
                save(&tx, &tip, r, now)?
            }
        }
        tx.execute("DELETE FROM gateway_onboarding WHERE sid=?", [sid])?;
        if !delete(&tx)? {
            return Ok(false);
        }
        if let Some(run) = live {
            for id in rows(&tx)? {
                let Some(r) = load(&tx, &id)? else { continue };
                if r["run_id"] != run["run_id"] || !flow::is_active(&r) {
                    continue;
                }
                let facts = Facts::from_stored(&r["facts"]).ok_or(Error::InvalidQuery)?;
                let end = flow::apply(
                    &r,
                    Event::End {
                        outcome: "deleted",
                        sessionless: false,
                    },
                    &facts,
                    now,
                );
                save(&tx, &id, &end.record, now)?;
            }
        }
        tx.commit()?;
        Ok(true)
    })();
    if last && !matches!(&result, Ok(true)) {
        hooks.set_run(true, false)?
    }
    if let Some(r) = live.filter(|_| matches!(&result, Ok(true))) {
        announce(hooks, sid, r, "deleted")
    }
    result
}
pub fn observe_tool_result(
    db: &mut Connection,
    sid: &str,
    valid: &[String],
    name: &str,
    (args, result): (&Value, &Value),
    now: f64,
    hooks: &mut impl RunHooks,
) -> Value {
    if !flow::applies_to(name) || !super::onboarding_session::builds_onboarding(valid) {
        return result.clone();
    }
    let mut parsed = match result.as_str() {
        Some(raw) => serde_json::from_str(raw).unwrap_or(Value::Null),
        None => result.clone(),
    };
    if parsed.is_object() {
        if let Ok(step) = advance(
            db,
            sid,
            Event::Applied {
                tool: name,
                args,
                result: &parsed,
            },
            now,
            hooks,
        ) {
            if let Some(facts) = Facts::from_stored(&step.record["facts"]) {
                let text = super::onboarding_text::reminder(
                    &step.reminder,
                    &step.record,
                    &facts,
                    None,
                    |_| None,
                );
                if result.is_string() && !text.is_empty() {
                    parsed["reminder"] = text.into();
                    return Value::String(parsed.to_string());
                }
            }
        }
    }
    result.clone()
}
crate::native::inputs::fields! {
    @module result_inputs;
    Record {
        run_id,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Section {
        run,
        seen,
    }
}

crate::native::inputs::required! {
    Current {
        facts,
    }
    Holder {
        step,
        was_active,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Holder {
        step,
    }
}

crate::native::inputs::assign! {
    Holder {
        set_step ["step"],
        set_was_active ["was_active"],
    }
}

crate::native::inputs::checks! {
    Section {
        run_is_not_false ["run"] ne => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[derive(Default)]
    struct Hooks(bool, usize);
    impl RunHooks for Hooks {
        fn set_run(&mut self, active: bool, _: bool) -> Result<()> {
            self.0 = active;
            Ok(())
        }
        fn on_ended(&mut self, _: &Value) {
            self.1 += 1
        }
    }
    #[test]
    fn refusal_and_idempotent_close() -> Result<()> {
        let mut db = Connection::open_in_memory()?;
        db.execute_batch("CREATE TABLE sessions(id TEXT PRIMARY KEY,profile_name TEXT,model_config TEXT,parent_session_id TEXT,end_reason TEXT,ended_at REAL,started_at REAL,last_active REAL,last_activity_at REAL,source TEXT,created_source TEXT,updated_at REAL);
            CREATE TABLE messages(session_id TEXT,body TEXT);
            INSERT INTO sessions(id,model_config) VALUES('s','{\"other\":1}')")?;
        let mut h = Hooks::default();
        start(&mut db, "s", &Facts::new("linux"), 1., "r", &mut h)?;
        assert!(!delete_chat(&mut db, "s", 2., &mut h, |_| Ok(false))?);
        assert!(h.0);
        assert_eq!(active_session_id(&db)?.as_deref(), Some("s"));
        for _ in 0..2 {
            advance(
                &mut db,
                "s",
                Event::End {
                    outcome: "skipped",
                    sessionless: false,
                },
                3.,
                &mut h,
            )?;
        }
        assert_eq!(h.1, 1);
        assert!(!h.0);
        assert_eq!(config(&db, "s")?.unwrap()["other"], 1);
        Ok(())
    }
}
