//! LOCAL reply holds are reconciled only against terminal admission receipts.
use super::response_filters::*;
use crate::persistence::{
    authority::admissions::{AdmissionRepository, AdmissionStatus},
    sqlite::conversation::_store::reply_delivery::{pending_reply_holds, settle_reply_visibility},
};
use rusqlite::{Connection, Result, TransactionBehavior};
use serde_json::{json, Value};
use std::collections::BTreeSet;

pub fn managed_reply_kwargs(frame: &Value) -> Value {
    let request: Value = frame["policy"]["request_json"]
        .as_str()
        .and_then(|s| serde_json::from_str(s).ok())
        .unwrap_or_default();
    request["turn_v1"]["automation_kind"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map_or_else(
            || json!({}),
            |kind| json!({"hold_silence_reply":true,"persist_user_display_kind":kind}),
        )
}
pub fn local_silence_verdict(
    result: &Value,
    kind: &str,
    expected: Option<bool>,
    candidate: Option<bool>,
) -> bool {
    result["silenced"].as_bool().unwrap_or_else(|| {
        candidate.unwrap_or_else(|| silence_allowed(kind, expected, false, result))
            && !failed(result)
            && is_intentional_silence_agent_result(
                result,
                result["final_response"].as_str().unwrap_or(""),
            )
    })
}
fn stamp(v: &mut Value, silent: bool) {
    if !v.is_object() {
        return;
    }
    v["silenced"] = json!(silent);
    if silent {
        v["final_response"] = json!("");
        v["pre_transform_response"] = Value::Null;
    }
}
pub fn settle_local_reply(
    db: &mut Connection,
    lineage: &[String],
    result: &mut Value,
    silent: bool,
) -> Result<bool> {
    let silent = result["silenced"].as_bool().unwrap_or(silent);
    stamp(result, silent);
    let Some(turn) = result["silence_turn_id"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
    else {
        return Ok(false);
    };
    match persist_visibility(db, lineage, result, &turn, silent) {
        Ok(settled) => Ok(settled),
        Err(_) => {
            eprintln!("Could not settle local reply visibility. The hold remains pending.");
            Ok(false)
        }
    }
}
fn persist_visibility(
    db: &mut Connection,
    lineage: &[String],
    result: &mut Value,
    turn: &str,
    silent: bool,
) -> Result<bool> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let mut settled = false;
    if lineage.is_empty() {
        if let Some(sid) = result["session_id"].as_str() {
            settled = settle_reply_visibility(&tx, sid, None, turn, silent)?
        }
    } else {
        for sid in lineage {
            settled |= settle_reply_visibility(&tx, sid, None, turn, silent)?
        }
    }
    tx.commit()?;
    if settled {
        for row in result["messages"].as_array_mut().into_iter().flatten() {
            if row["display_metadata"]["pending_silence_turn"] == turn {
                if !silent {
                    if let Some(m) = row.as_object_mut() {
                        m.remove("display_kind");
                    }
                }
                if let Some(m) = row["display_metadata"].as_object_mut() {
                    m.remove("pending_silence_turn");
                    m.insert("settled_silence_turn".into(), json!(turn));
                }
            }
        }
    }
    Ok(settled)
}
pub fn settle_local_reply_for_runner(
    db: &mut Connection,
    lineage: &[String],
    result: &mut Value,
    silent: bool,
    captured: Option<&mut Value>,
) -> Result<bool> {
    let settled = settle_local_reply(db, lineage, result, silent);
    if let Some(v) = captured.and_then(|c| c.get_mut("result")) {
        stamp(v, result["silenced"].as_bool().unwrap_or(silent))
    }
    settled
}
pub fn settle_stale_local_reply(
    db: &mut Connection,
    lineage: &[String],
    result: &mut Value,
    kind: &str,
    expected: Option<bool>,
) -> Result<bool> {
    let silent = local_silence_verdict(result, kind, expected, None);
    settle_local_reply(db, lineage, result, silent)
}
pub fn settle_managed_reply(
    db: &mut Connection,
    lineage: &[String],
    result: &mut Value,
    kind: &str,
) -> Result<String> {
    let silent = local_silence_verdict(result, kind, None, None);
    let text = if silent {
        String::new()
    } else {
        strip_trailing_silence_marker(result["final_response"].as_str().unwrap_or("")).to_owned()
    };
    settle_local_reply(db, lineage, result, silent)?;
    result["final_response"] = json!(text);
    Ok(text)
}
pub struct QueuedReply<'a> {
    pub kind: &'a str,
    pub expected: Option<bool>,
    pub candidate: Option<bool>,
    pub allow_silence: bool,
    pub text: String,
    pub original: Option<&'a mut Value>,
    pub queued_held_reply: Option<String>,
}
pub fn settle_queued_local_reply(
    db: &mut Connection,
    lineage: &[String],
    result: &mut Value,
    context: &mut QueuedReply<'_>,
    normalize_empty: impl FnOnce(&Value) -> String,
) -> Result<bool> {
    let silent = local_silence_verdict(result, context.kind, context.expected, context.candidate);
    if !silent && context.text.is_empty() {
        context.text = normalize_empty(result)
    }
    settle_local_reply(db, lineage, result, silent)?;
    if result["silence_turn_id"]
        .as_str()
        .is_some_and(|s| !s.is_empty())
        && !silent
        && result["response_previewed"] != true
        && !is_intentional_silence_response(&context.text)
    {
        context.queued_held_reply = Some(strip_trailing_silence_marker(&context.text).to_owned())
    }
    if let Some(original) = context.original.as_deref_mut() {
        stamp(original, silent);
        if !silent
            && silence_allowed(
                context.kind,
                context.expected,
                context.allow_silence,
                result,
            )
        {
            if let Some(s) = original["final_response"].as_str() {
                let text = strip_trailing_silence_marker(s).to_owned();
                original["final_response"] = json!(text)
            }
        }
    }
    Ok(silent)
}
pub fn reconcile_local_replies(
    db: &mut Connection,
    lineage: &[String],
    admissions: &impl AdmissionRepository,
) -> Result<usize> {
    let tx = db.transaction()?;
    let mut owners = BTreeSet::new();
    for sid in lineage {
        owners.extend(pending_reply_holds(&tx, sid)?)
    }
    tx.commit()?;
    let mut count = 0;
    for (turn, id) in &owners {
        if id.is_empty() || owners.iter().any(|(t, a)| t == turn && a != id) {
            continue;
        }
        let Ok(Some(row)) = admissions.get(id) else {
            continue;
        };
        if row.status != AdmissionStatus::Terminal || !lineage.contains(&row.target_session_id) {
            continue;
        }
        let Ok(saved) = admissions.settled_result(id, None, None) else {
            continue;
        };
        if saved.is_none() && row.outcome.as_deref() == Some("completed") {
            continue;
        }
        let silent = row.outcome.as_deref() == Some("completed")
            && saved
                .and_then(|s| s.result)
                .and_then(|m| m.get("result")?["silenced"].as_bool())
                == Some(true);
        let mut result = json!({"silence_turn_id":turn});
        if settle_local_reply(db, lineage, &mut result, silent)? {
            count += 1
        }
    }
    Ok(count)
}

#[test]
fn storage_failure_keeps_visibility_pending_without_losing_reply() {
    let mut db = Connection::open_in_memory().unwrap();
    let mut result = json!({"session_id":"s","silence_turn_id":"t","final_response":"ok","messages":[{"display_metadata":{"pending_silence_turn":"t"}}]});
    let mut ctx = QueuedReply {
        kind: "user",
        expected: Some(true),
        candidate: None,
        allow_silence: false,
        text: String::new(),
        original: None,
        queued_held_reply: None,
    };
    assert!(
        !settle_queued_local_reply(&mut db, &[], &mut result, &mut ctx, |_| "answer".into())
            .unwrap()
    );
    assert_eq!(ctx.queued_held_reply.as_deref(), Some("answer"));
    assert_eq!(
        result["messages"][0]["display_metadata"]["pending_silence_turn"],
        "t"
    );
    assert_eq!(
        settle_managed_reply(&mut db, &[], &mut result, "user").unwrap(),
        "ok"
    );
}

#[test]
fn committed_reply_visibility_matches_memory() {
    for silent in [false, true] {
        let mut db = Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE messages(session_id TEXT,body TEXT)")
            .unwrap();
        let message = json!({"role":"assistant","display_kind":"hidden","display_metadata":{"pending_silence_turn":"t"}});
        db.execute(
            "INSERT INTO messages VALUES ('s',?1)",
            [message.to_string()],
        )
        .unwrap();
        let mut result = json!({"session_id":"s","silence_turn_id":"t","messages":[message]});
        assert!(settle_local_reply(&mut db, &[], &mut result, silent).unwrap());
        let body: String = db
            .query_row("SELECT body FROM messages", [], |r| r.get(0))
            .unwrap();
        let saved: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(saved["display_metadata"]["settled_silence_turn"], "t");
        assert_eq!(saved["display_kind"] == "hidden", silent);
        let current = &result["messages"][0];
        assert_eq!(current["display_metadata"], saved["display_metadata"]);
        assert_eq!(current["display_kind"], saved["display_kind"]);
        assert_eq!(current.get("display_kind").is_some(), silent);
    }
}

crate::native::inputs::fields! {
    Metadata {
        pending_silence_turn,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Result {
        final_response || "",
        messages => [],
        response_previewed,
        silence_turn_id,
        silenced,
    }
    Row {
        display_metadata || {},
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Value {
        silenced,
    }
}

crate::native::inputs::required! {
    Captured {
        result,
    }
    Frame {
        policy,
    }
    Result {
        session_id,
        silenced,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Captured {
        result,
    }
    Original {
        final_response,
    }
    Turn {
        automation_kind,
    }
}

crate::native::inputs::edits! {
    Metadata {
        pop_pending_silence_turn remove ["pending_silence_turn"] => null,
    }
    Row {
        pop_display_kind remove ["display_kind"] => null,
    }
}

crate::native::inputs::assign! {
    Metadata {
        set_settled_silence_turn ["settled_silence_turn"],
    }
    Original {
        set_final_response ["final_response"],
        set_silenced ["silenced"],
    }
    Result {
        set_final_response ["final_response"],
    }
    Row {
        set_display_metadata ["display_metadata"],
    }
}

crate::native::inputs::checks! {
    Result {
        has_response_previewed ["response_previewed"] truthy,
        has_silence_turn_id ["silence_turn_id"] truthy,
    }
    Value {
        silenced_is_true ["silenced"] eq => true,
    }
}
