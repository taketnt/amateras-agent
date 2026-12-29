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
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let mut settled = false;
    if lineage.is_empty() {
        if let Some(sid) = result["session_id"].as_str() {
            settled = settle_reply_visibility(&tx, sid, None, &turn, silent)?
        }
    } else {
        for sid in lineage {
            settled |= settle_reply_visibility(&tx, sid, None, &turn, silent)?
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
    let settled = settle_local_reply(db, lineage, result, silent)?;
    if settled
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
