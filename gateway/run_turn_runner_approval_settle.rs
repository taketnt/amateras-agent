//! Deadline notices are one-shot and bound to the original session and generation.
use super::{
    bot_peer_notices::automatic_notices_allowed,
    platforms::{
        base_chunking::fitting_prefix,
        base_exec_approval::{
            approval_kind_of, approval_timeout_seconds, format_approval_window, is_schedule_kind,
            ApprovalKind,
        },
    },
    turn_context::TurnContext,
};
use serde_json::{json, Value};
pub struct TimeoutNotice {
    key: String,
    sid: String,
    generation: i64,
    request: String,
    command: String,
    card: Option<String>,
    seconds: u64,
    reason: String,
    kind: ApprovalKind,
}
pub fn register_timeout_notice(
    ctx: &TurnContext,
    redacted: &Value,
    command: &str,
    card_message_id: Option<&str>,
) -> Option<TimeoutNotice> {
    let request = redacted["request_id"]
        .as_str()
        .filter(|id| !id.trim().is_empty())?;
    if ctx.session_key().is_empty() || !ctx.still_current() {
        return None;
    }
    let seconds = redacted["timeout_s"]
        .as_u64()
        .unwrap_or_else(|| approval_timeout_seconds(&ctx.user_config["approvals"], u64::MAX));
    let kind = approval_kind_of(redacted);
    let reason = if is_schedule_kind(kind) {
        ""
    } else {
        redacted["description"]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or("Review required")
    };
    Some(TimeoutNotice {
        key: ctx.session_key().into(),
        sid: ctx.session_id().into(),
        generation: ctx.generation(),
        request: request.into(),
        command: command.into(),
        card: card_message_id.filter(|s| !s.is_empty()).map(String::from),
        seconds,
        reason: reason.into(),
        kind,
    })
}
fn escape_fences(s: &str) -> String {
    let mut out = String::new();
    for part in s.split_inclusive(|c| c != '\x60') {
        let ticks = part.bytes().take_while(|b| *b == 0x60).count();
        if ticks < 3 {
            out.push_str(part)
        } else {
            for n in 0..ticks {
                if n > 0 {
                    out.push('\u{200b}')
                }
                out.push('\x60')
            }
            out.push_str(&part[ticks..]);
        }
    }
    out
}
pub fn timed_out_card_body(
    notice: &str,
    command: &str,
    reason: &str,
    max: usize,
    measure: &dyn Fn(&str) -> usize,
) -> Option<String> {
    let command = escape_fences(command);
    let reason = escape_fences(reason);
    let clipped = |s: &str, limit: usize| {
        if measure(s) <= limit {
            return s.to_owned();
        }
        let budget = limit.saturating_sub(measure("..."));
        format!("{}...", &s[..fitting_prefix(s, budget, measure)])
    };
    let flag = if reason.is_empty() {
        String::new()
    } else {
        format!("\nReason: {}", clipped(&reason, 500))
    };
    let frame = |shown: &str| format!("{notice}{flag}\n\x60\x60\x60\n{shown}\n\x60\x60\x60");
    let budget = max.checked_sub(measure(&frame("")))?;
    let body = frame(&clipped(&command, budget));
    (measure(&body) <= max).then_some(body)
}
impl TimeoutNotice {
    /// A finalized edit counts only if the adapter positively confirms it.
    pub fn settle(
        self,
        ctx: &TurnContext,
        request: &str,
        reason: &str,
        max: usize,
        measure: &dyn Fn(&str) -> usize,
        edit: impl FnOnce(&str, &str) -> Value,
    ) -> bool {
        if reason != "timeout"
            || request != self.request
            || self.key != ctx.session_key()
            || self.sid != ctx.session_id()
            || self.generation != ctx.generation()
            || !ctx.still_current()
            || !automatic_notices_allowed(&ctx.source)
        {
            return false;
        }
        let label = if is_schedule_kind(self.kind) {
            "Schedule approval"
        } else {
            "Approval"
        };
        let notice = format!(
            "{label} timed out after {}.",
            format_approval_window(self.seconds)
        );
        if let Some(card) = self.card {
            if let Some(body) =
                timed_out_card_body(&notice, &self.command, &self.reason, max, measure)
            {
                let result = edit(&card, &body);
                if result["success"] == true && result["raw_response"]["skipped"] != true {
                    return true;
                }
            }
        }
        ctx.status(
            "approval.timeout",
            &json!({"text":notice,"request_id":request,"interim":true}),
        )
        .is_ok()
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    ApprovalData {
        description,
        request_id,
        timeout_s,
    }
    Raw {
        skipped,
    }
}
