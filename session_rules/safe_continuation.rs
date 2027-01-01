//! Evaluate only raw rows from the last user turn. Never repair evidence first.
use super::{
    display_kinds::is_machinery, tool_outcomes::is_unfinished_tool_result,
    turns::coalesce_tool_call_id,
};
use serde_json::Value;
use std::collections::HashSet;

#[derive(Debug, Default, Clone, Copy)]
pub struct Fences {
    pub has_unverified_hold: Option<bool>,
    pub user_stopped: Option<bool>,
    pub pending_wait: Option<bool>,
    pub followup_started: Option<bool>,
}
#[derive(Debug, PartialEq)]
pub struct Verdict<'a> {
    pub reason: &'static str,
    pub completed_tool_call_ids: Vec<&'a str>,
}
impl Verdict<'_> {
    pub fn eligible(&self) -> bool {
        self.reason == "verified_post_tool_answer_only"
    }
}
fn text(row: &Value) -> bool {
    let nonempty = |v: &Value| v.as_str().is_some_and(|s| !s.trim().is_empty());
    nonempty(&row["content"])
        || row["content"].as_array().is_some_and(|a| {
            a.iter()
                .any(|p| p["type"] == "text" && nonempty(&p["text"]))
        })
}
pub fn evaluate_safe_continuation(rows: &[Value], f: Fences) -> Verdict<'_> {
    let mut completed = Vec::new();
    let reason = scan(rows, f, &mut completed);
    Verdict {
        reason,
        completed_tool_call_ids: completed,
    }
}
fn scan<'a>(rows: &'a [Value], f: Fences, completed: &mut Vec<&'a str>) -> &'static str {
    let mut unknown = false;
    for (flag, reason) in [
        (f.has_unverified_hold, "unverified_worker_hold"),
        (f.user_stopped, "user_stopped"),
        (f.pending_wait, "pending_wait"),
        (f.followup_started, "followup_already_started"),
    ] {
        match flag {
            Some(true) => return reason,
            None => unknown = true,
            _ => (),
        }
    }
    if unknown {
        return "fence_unreadable";
    }
    if !rows.first().is_some_and(|m| m["role"] == "user") {
        return "missing_turn_anchor";
    }
    let mut waiting = None;
    let mut seen = HashSet::new();
    for m in &rows[1..] {
        if !m.is_object() {
            return "malformed_row";
        }
        match m["role"].as_str() {
            Some("user") if is_machinery(m) => continue,
            Some("user") => return "unexpected_user_row",
            Some("assistant") => {
                if m["finish_reason"] == "interrupted"
                    || m["display_metadata"]["interrupted"] == true
                {
                    return "user_stopped";
                }
                if waiting.is_some() {
                    return "unanswered_tool_call";
                }
                let calls = match &m["tool_calls"] {
                    Value::Null => &[][..],
                    Value::Array(a) => a.as_slice(),
                    _ => return "malformed_row",
                };
                if calls.is_empty() {
                    return if m["display_kind"].is_null() && text(m) {
                        "already_answered"
                    } else {
                        "followup_already_started"
                    };
                }
                if calls.len() != 1 {
                    return "parallel_tool_round";
                }
                let id = coalesce_tool_call_id(&calls[0]);
                if id.is_empty() || !seen.insert(id) {
                    return "unidentified_tool_call";
                }
                waiting = Some(id);
            }
            Some("tool") => {
                let Some(id) = waiting.take() else {
                    return "unmatched_tool_result";
                };
                if m["tool_call_id"].as_str().map(str::trim) != Some(id) {
                    return "unmatched_tool_result";
                }
                if is_unfinished_tool_result(m) {
                    return "unverified_tool_result";
                }
                completed.push(id);
            }
            _ => return "unexpected_message_role",
        }
    }
    if waiting.is_some() {
        "unanswered_tool_call"
    } else if completed.is_empty() {
        "no_verified_tool_result"
    } else {
        "verified_post_tool_answer_only"
    }
}

crate::native::records::labels! {
    pub enum ContinuationReason {
        Eligible => "verified_post_tool_answer_only",
        FenceUnreadable => "fence_unreadable",
        UnverifiedWorkerHold => "unverified_worker_hold",
        UserStopped => "user_stopped",
        PendingWait => "pending_wait",
        FollowupAlreadyStarted => "followup_already_started",
        MissingTurnAnchor => "missing_turn_anchor",
        MalformedRow => "malformed_row",
        UnexpectedUserRow => "unexpected_user_row",
        UnexpectedMessageRole => "unexpected_message_role",
        AlreadyAnswered => "already_answered",
        ParallelToolRound => "parallel_tool_round",
        UnidentifiedToolCall => "unidentified_tool_call",
        UnansweredToolCall => "unanswered_tool_call",
        UnmatchedToolResult => "unmatched_tool_result",
        UnverifiedToolResult => "unverified_tool_result",
        NoVerifiedToolResult => "no_verified_tool_result",
    }
}

crate::native::inputs::fields! {
    Metadata {
        interrupted,
    }
    Msg {
        content,
        display_kind,
        display_metadata,
        finish_reason,
        role,
        tool_call_id || "",
        tool_calls,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Part {
        text || "",
        type_field ["type"],
    }
}

crate::native::inputs::checks! {
    Metadata {
        interrupted_is_true ["interrupted"] eq => true,
    }
    Msg {
        display_kind_is_null ["display_kind"] eq => null,
        finish_reason_is_interrupted ["finish_reason"] eq => "interrupted",
    }
    Part {
        type_is_text ["type"] eq => "text",
    }
}

crate::native::inputs::normalized! {
    Msg {
        tool_call_id_strip ["tool_call_id"] trim true true => "",
    }
    Part {
        text_strip ["text"] trim true true => "",
    }
}
