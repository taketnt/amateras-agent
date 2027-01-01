//! A subagent suffix alone cannot authorize a transcript.
use super::session_stored_reads::read_transcript;
use crate::persistence::sqlite::conversation::_store::{
    sessions::{get_session, parse_model_config},
    sql_common::{in_one_read, resume_lineage_ids},
    stored_reads::subagent_session_ids,
};
use rusqlite::{Connection, Result};
use serde_json::{json, Value};
use std::collections::HashSet;

pub fn unavailable(sid: &str, subagent: &str, running: bool) -> Value {
    json!({"session_id":sid,"rows":[],"next_cursor":null,"reset":true,"subagent_id":subagent,
        "available":false,"running":running,"child_session_id":null})
}

fn owned_chain(db: &Connection, id: &str, owners: &[String]) -> Result<Option<Vec<String>>> {
    let mut current = id.to_string();
    let mut seen = HashSet::new();
    let mut chain = vec![];
    let mut delegated = false;
    while seen.insert(current.clone()) {
        let Some(row) = get_session(db, &current)? else {
            return Ok(None);
        };
        let Some(parent) = row["parent_session_id"].as_str().filter(|p| !p.is_empty()) else {
            return Ok(None);
        };
        let cfg = parse_model_config(&row["model_config"]);
        if !delegated {
            chain.push(current.clone());
        }
        if cfg["_delegate_from"] == parent {
            delegated = true;
        } else if row["source"] == "tool"
            || cfg["_branched_from"] == parent
            || cfg["_reset_from"] == parent
            || get_session(db, parent)?.is_none_or(|p| p["end_reason"] != "compression")
        {
            return Ok(None);
        }
        if owners.iter().any(|v| v == parent) {
            if !delegated {
                return Ok(None);
            }
            chain.reverse();
            return Ok(Some(chain));
        }
        current = parent.to_owned();
    }
    Ok(None)
}
pub fn stored_child_session(
    db: &Connection,
    subagent: &str,
    owners: &[String],
) -> Result<Option<Vec<String>>> {
    if subagent.is_empty() || owners.is_empty() {
        return Ok(None);
    }
    let mut continued = HashSet::new();
    let mut owned = vec![];
    for id in subagent_session_ids(db, subagent, "_subagent_id")? {
        if let Some(chain) = owned_chain(db, &id, owners)? {
            continued.extend(chain.iter().rev().skip(1).cloned());
            owned.push(chain);
        }
    }
    Ok(owned
        .into_iter()
        .find(|chain| chain.last().is_some_and(|id| !continued.contains(id))))
}

/// Authorize the parent and pin its current physical target in the caller's live roster.
pub fn subagent_transcript(
    db: &Connection,
    params: &Value,
    authorize: impl FnOnce(&str, &str) -> Option<(String, bool)>,
    summary: impl Fn(&Value) -> Option<Value>,
    project: impl Fn(Value) -> Option<Value>,
) -> Result<Value> {
    super::session_stored_reads::transcript_params(params)?;
    let sid = params["session_id"]
        .as_str()
        .filter(|v| !v.is_empty())
        .ok_or(rusqlite::Error::InvalidQuery)?;
    let sub = params["subagent_id"]
        .as_str()
        .filter(|v| !v.is_empty())
        .ok_or(rusqlite::Error::InvalidQuery)?;
    let (target, running) = authorize(sid, sub).ok_or(rusqlite::Error::InvalidQuery)?;
    in_one_read(db, |db| {
        let owners = resume_lineage_ids(db, &target)?;
        let Some(chain) = stored_child_session(db, sub, &owners)? else {
            return Ok(unavailable(sid, sub, running));
        };
        let child = chain.last().ok_or(rusqlite::Error::InvalidQuery)?;
        let mut page = read_transcript(db, child, &chain, params, summary, project)?;
        page["subagent_id"] = json!(sub);
        page["available"] = json!(true);
        page["running"] = json!(running);
        page["child_session_id"] = json!(child);
        Ok(page)
    })
}

crate::native::inputs::fields! {
    @module result_inputs;
    Record {
        agent,
    }
}
