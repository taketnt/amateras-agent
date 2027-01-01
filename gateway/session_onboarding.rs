//! Default-profile setup records. Replacements preserve chat history.
use super::session_controls::{denied, fields, invalid, AuthorityConnection, ControlResult};
use crate::{
    persistence::core::errors::AuthorityRefusal,
    session_rules::onboarding_flow::{self as flow, Event, Facts},
};
use rusqlite::{params, Connection, TransactionBehavior};
use serde_json::{json, Value};

pub const ONBOARDING_PROFILE: &str = "default";
fn storage(_: rusqlite::Error) -> AuthorityRefusal {
    AuthorityRefusal::new("storage_error")
}
fn ensure(db: &Connection) -> ControlResult<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS gateway_onboarding(
        sid TEXT PRIMARY KEY REFERENCES sessions(id),record TEXT NOT NULL,updated REAL NOT NULL)",
    )
    .map_err(storage)
}
pub fn start(
    c: &AuthorityConnection,
    db: &mut Connection,
    params: &Value,
    facts: &Facts,
    now: f64,
    create: impl FnOnce(&rusqlite::Transaction<'_>) -> ControlResult<(String, String)>,
) -> ControlResult {
    fields(params, &["profile", "rerun", "fresh_launch"])?;
    c.authorize("session:create", params)?;
    if c.profile() != ONBOARDING_PROFILE {
        return Err(denied());
    }
    if !now.is_finite()
        || ["rerun", "fresh_launch"]
            .iter()
            .any(|k| params.get(*k).is_some_and(|v| !v.is_boolean()))
    {
        return Err(invalid());
    }
    let tx = db
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(storage)?;
    ensure(&tx)?;
    let rows = {
        let mut stmt=tx.prepare("SELECT sid,record FROM gateway_onboarding JOIN sessions ON id=sid
            WHERE COALESCE(profile_name,'default')='default' ORDER BY gateway_onboarding.updated DESC,sid").map_err(storage)?;
        let rows = stmt
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
            .map_err(storage)?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .map_err(storage)?
    };
    let mut selected = None;
    let mut replaced = Vec::new();
    for (sid, raw) in rows {
        let record: Value = serde_json::from_str(&raw).map_err(|_| invalid())?;
        if !flow::is_active(&record) {
            continue;
        }
        if selected.is_none() && params["fresh_launch"] != true && params["rerun"] != true {
            selected = Some((sid, record));
            continue;
        }
        let snapshot = Facts::from_stored(&record["facts"]).ok_or_else(invalid)?;
        let step = flow::apply(
            &record,
            Event::End {
                outcome: "replaced",
                sessionless: false,
            },
            &snapshot,
            now,
        );
        tx.execute(
            "UPDATE gateway_onboarding SET record=?1,updated=?2 WHERE sid=?3",
            params![step.record.to_string(), now, sid],
        )
        .map_err(storage)?;
        replaced.push(sid);
    }
    let resumed = selected.is_some();
    let (sid, record) = if let Some(pair) = selected {
        pair
    } else {
        let (sid, run) = create(&tx)?;
        if sid.is_empty() || run.is_empty() {
            return Err(invalid());
        }
        let record = flow::new_record(facts, now, &run);
        if tx.execute("INSERT INTO gateway_onboarding(sid,record,updated)
            SELECT id,?2,?3 FROM sessions WHERE id=?1 AND COALESCE(profile_name,'default')='default'",
            params![sid,record.to_string(),now]).map_err(storage)?!=1{return Err(denied());}
        (sid, record)
    };
    tx.commit().map_err(storage)?;
    Ok(
        json!({"session_id":sid,"run_id":record["run_id"],"resumed":resumed,
        "withdraw_setup_cards":replaced,"next_beat":flow::next_beat(&record)}),
    )
}
pub fn skip(c: &AuthorityConnection, db: &mut Connection, p: &Value, now: f64) -> ControlResult {
    fields(p, &["session_id", "profile"])?;
    let sid = c.session(p, "session:control")?;
    if c.profile() != ONBOARDING_PROFILE || !now.is_finite() {
        return Err(denied());
    }
    let tx = db
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(storage)?;
    ensure(&tx)?;
    use rusqlite::OptionalExtension;
    let raw = tx
        .query_row(
            "SELECT record FROM gateway_onboarding WHERE sid=?1",
            [sid],
            |r| r.get::<_, String>(0),
        )
        .optional()
        .map_err(storage)?;
    let Some(raw) = raw else {
        return Ok(json!({"skipped":false}));
    };
    let record: Value = serde_json::from_str(&raw).map_err(|_| invalid())?;
    let snapshot = Facts::from_stored(&record["facts"]).ok_or_else(invalid)?;
    let step = flow::apply(
        &record,
        Event::End {
            outcome: "skipped",
            sessionless: false,
        },
        &snapshot,
        now,
    );
    tx.execute(
        "UPDATE gateway_onboarding SET record=?1,updated=?2 WHERE sid=?3",
        params![step.record.to_string(), now, sid],
    )
    .map_err(storage)?;
    tx.commit().map_err(storage)?;
    Ok(json!({"skipped":step.result["skipped_all"]==true,"withdraw":"setup_beat"}))
}

crate::native::inputs::required! {
    Plan {
        claimed,
        facts,
        opening,
        replaced,
        stored,
    }
    Staged {
        policy,
        session_id,
    }
    StoredRecord {
        facts,
    }
}

crate::native::inputs::assign! {
    Plan {
        set_claimed ["claimed"],
        set_facts ["facts"],
        set_opening ["opening"],
        set_replaced ["replaced"],
        set_stored ["stored"] => null,
    }
}
