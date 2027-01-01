//! Evidence for the interrupted turn only. A recorded dispatch is not proof of success.
use super::session_transcript::load_transcript;
use crate::session_rules::{
    recovery::tool_run_end,
    turns::{
        coalesce_tool_call_id, ordered_tool_call_uids, tool_call_id_variants,
        tool_result_id_variants, TOOL_CALL_UIDS,
    },
};
use rusqlite::Connection;
use serde_json::Value;
use std::collections::HashSet;

pub const UNREAD_RECORD:&str="\n\nWhether the interrupted turn made tool calls could not be read back; any action requested after the last user message may have run. Inspect state before repeating it.";
#[derive(Default)]
pub struct ResumeEvidence {
    pub history: Vec<Value>,
    pub dispatched: HashSet<String>,
    pub unread: bool,
}
fn chatter(m: &Value) -> bool {
    m["role"] == "user" && m["observed"] == true && !m["content"].is_null() && m["content"] != ""
}
fn last_user_uid(rows: &[Value], separate: bool) -> Option<&str> {
    let m = rows
        .iter()
        .rev()
        .find(|m| m["role"] == "user" && !(separate && chatter(m)))?;
    let uid = m["message_uid"].as_str().filter(|s| !s.is_empty())?;
    Some(
        m["_absorbed_message_uids"]
            .as_array()
            .and_then(|v| {
                v.iter()
                    .rev()
                    .filter_map(Value::as_str)
                    .find(|s| !s.is_empty())
            })
            .unwrap_or(uid),
    )
}
fn last_turn(rows: &[Value]) -> &[Value] {
    &rows[rows
        .iter()
        .rposition(|m| m["role"] == "user")
        .map_or(0, |i| i + 1)..]
}
fn calls(m: &Value) -> &[Value] {
    m["tool_calls"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
}

pub fn resume_evidence_history(
    db: &Connection,
    entry_sid: &str,
    context_sid: &str,
    snapshot: &[Value],
    agent_history: &[Value],
    separate_observed: bool,
    mut dispatched: impl FnMut(&str, &str) -> HashSet<String>,
) -> ResumeEvidence {
    let fallback = || ResumeEvidence {
        history: agent_history.to_vec(),
        ..Default::default()
    };
    if context_sid.is_empty()
        || entry_sid != context_sid
        || last_user_uid(snapshot, false).is_none()
    {
        return fallback();
    }
    let Ok(mut raw) = load_transcript(db, context_sid) else {
        return ResumeEvidence {
            unread: true,
            ..fallback()
        };
    };
    let Some(uid) = last_user_uid(snapshot, separate_observed) else {
        return fallback();
    };
    if last_user_uid(&raw, separate_observed) != Some(uid) {
        return fallback();
    }
    raw.retain(|m| {
        !(matches!(m["role"].as_str(), Some("system" | "session_meta"))
            || separate_observed && chatter(m))
    });
    let mut sent = HashSet::new();
    for m in last_turn(&raw) {
        if m["role"] == "assistant" && !calls(m).is_empty() {
            if let Some(id) = m["message_uid"].as_str().filter(|s| !s.is_empty()) {
                sent.extend(dispatched(context_sid, id));
            }
        }
    }
    ResumeEvidence {
        history: raw,
        dispatched: sent,
        unread: false,
    }
}

type Matched<'a> = ((usize, usize), HashSet<&'a str>);
fn shown_calls(history: &[Value]) -> Vec<Matched<'_>> {
    let turn = last_turn(history);
    let mut shown = Vec::new();
    let mut i = 0;
    while i < turn.len() {
        if turn[i]["role"] != "assistant" {
            i += 1;
            continue;
        }
        let first = i;
        while i < turn.len() && turn[i]["role"] == "assistant" {
            i += 1;
        }
        let end = tool_run_end(turn, i);
        let mut results: Vec<_> = turn[i..end]
            .iter()
            .filter(|r| r["_projected_orphan"] != true)
            .map(|r| tool_result_id_variants(&r["tool_call_id"]))
            .collect();
        for row in (first..i).rev() {
            for (pos, tc) in calls(&turn[row]).iter().enumerate() {
                let ids = tool_call_id_variants(tc);
                if let Some(hit) = results.iter().position(|r| !ids.is_disjoint(r)) {
                    results.remove(hit);
                    shown.push(((row, pos), ids));
                }
            }
        }
        i = end;
    }
    shown
}

fn call_line(tc: &Value) -> String {
    let f = &tc["function"];
    let name = f["name"]
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or("(unnamed tool)");
    let args = &f["arguments"];
    let args = args
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| args.to_string());
    let mut short: String = args.chars().take(300).collect();
    if args.chars().count() > 300 {
        short.push('…');
    }
    let id = coalesce_tool_call_id(tc);
    format!(
        "- {name} {short} (call id {})",
        if id.is_empty() { "unknown" } else { id }
    )
}

/// Pass the actual replay projection when interrupted read-only blocks have been removed.
pub fn unanswered_tool_calls_record(e: &ResumeEvidence, shown: Option<&[Value]>) -> String {
    if e.unread {
        return UNREAD_RECORD.into();
    }
    let own: HashSet<_> = shown_calls(&e.history)
        .into_iter()
        .map(|(k, _)| k)
        .collect();
    let mut available = shown_calls(shown.unwrap_or(&e.history));
    let mut lines = Vec::new();
    let mut count = 0;
    for (row, m) in last_turn(&e.history).iter().enumerate() {
        if m["role"] != "assistant" {
            continue;
        }
        let list = calls(m);
        for (pos, (tc, uid)) in list
            .iter()
            .zip(ordered_tool_call_uids(list, &m[TOOL_CALL_UIDS]))
            .enumerate()
        {
            let ids = tool_call_id_variants(tc);
            if own.contains(&(row, pos)) {
                if let Some(hit) = available.iter().position(|(_, r)| !r.is_disjoint(&ids)) {
                    available.remove(hit);
                    continue;
                }
            }
            count += 1;
            if count > 8 {
                continue;
            }
            let mut line = call_line(tc);
            if uid.is_some_and(|id| e.dispatched.contains(id)) {
                line.push_str(" — dispatch recorded; may have run, completion unconfirmed");
            }
            lines.push(line);
        }
    }
    if count == 0 {
        return String::new();
    }
    if count > 8 {
        lines.push(format!("- … and {} more", count - 8));
    }
    format!("\n\nThese tool calls of the interrupted turn have no result in the history (outcome UNKNOWN; they may have run):\n{}",lines.join("\n"))
}

crate::native::inputs::fields! {
    Msg {
        role,
        tool_calls,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Row {
        role,
    }
}

pub const ARGS_CHARS: usize = 300;
pub const MAX_CALLS: usize = 8;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Raw {
        tool_calls,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Fn {
        arguments,
        name,
    }
    Follower {
        projected_orphan ["_projected_orphan"],
        role,
        tool_call_id,
    }
    Tc {
        function,
    }
}

crate::native::inputs::checks! {
    Follower {
        has_projected_orphan ["_projected_orphan"] truthy,
        role_is_not_tool ["role"] ne => "tool",
    }
    Msg {
        role_is_assistant ["role"] eq => "assistant",
        role_is_not_assistant ["role"] ne => "assistant",
    }
    Row {
        role_is_user ["role"] eq => "user",
    }
}
