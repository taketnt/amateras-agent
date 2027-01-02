//! Literal follow-up messages for an explicitly authorized single-query host.
use serde_json::Value;
use std::io::{self, Write};

pub const LEFTOVER_STEER_TURN_LIMIT: usize = 3;
pub const KANBAN_TASK_ENV: &str = "AMATERAS_KANBAN_TASK";

pub fn pop_pending_steer(result: &mut Value, into: &mut Vec<String>) {
    if let Some(Value::String(text)) = result
        .as_object_mut()
        .and_then(|m| m.remove("pending_steer"))
    {
        if !text
            .trim_matches(super::input_sanitize::whitespace)
            .is_empty()
        {
            into.push(text);
        }
    }
}

pub fn drain_buffered_steer(drain: impl FnOnce() -> Option<String>, into: &mut Vec<String>) {
    if let Some(text) = drain().filter(|text| {
        !text
            .trim_matches(super::input_sanitize::whitespace)
            .is_empty()
    }) {
        into.push(text);
    }
}

/// Follow-up turns run only after a settled turn, and never in a Kanban worker.
pub fn may_run_steer_turns(result: &Value) -> bool {
    std::env::var(KANBAN_TASK_ENV)
        .unwrap_or_default()
        .trim_matches(super::input_sanitize::whitespace)
        .is_empty()
        && result.is_object()
        && !crate::native::json_truthy(&result["failed"])
}

pub fn report_undelivered_steers(steers: &[String]) {
    let mut stderr = io::stderr().lock();
    for steer in steers {
        let _ = writeln!(
            stderr,
            "amateras: /steer not delivered (the run ended first): {steer}"
        );
        let _ = stderr.flush();
    }
}

/// Run handed-back steers as follow-up turns, then report any left on stderr. Returns turns run.
/// Safer than upstream: `authorize` rechecks each literal message (a refusal reports it
/// unsent), and `limit` never exceeds `LEFTOVER_STEER_TURN_LIMIT`.
pub fn deliver_leftover_steers(
    mut take: impl FnMut() -> Vec<String>,
    mut run_turn: Option<&mut dyn FnMut(&str) -> bool>,
    authorize: impl Fn(&str) -> bool,
    mut may_run: bool,
    limit: usize,
) -> usize {
    let mut ran = 0;
    while let Some(run) = run_turn
        .as_mut()
        .filter(|_| may_run && ran < limit.min(LEFTOVER_STEER_TURN_LIMIT))
    {
        let steers = take();
        if steers.is_empty() {
            return ran;
        }
        let literal = steers.join("\n");
        if !authorize(&literal) {
            report_undelivered_steers(&steers);
            return ran;
        }
        ran += 1;
        may_run = run(&literal);
    }
    report_undelivered_steers(&take());
    ran
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new("AMATERAS_KANBAN_TASK", InputType::Text, None)]
};

crate::native::inputs::fields! {
    @module result_inputs;
    Result {
        failed,
    }
}

crate::native::inputs::required! {
    Result {
        pending_steer,
    }
}

crate::native::inputs::edits! {
    Result {
        pop_pending_steer remove ["pending_steer"] => null,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::cell::RefCell;

    #[test]
    fn failed_turn_does_not_accept_followups() {
        assert!(!may_run_steer_turns(&json!({"failed": "error"})));
        assert!(!may_run_steer_turns(&json!("done")));
        let mut pending = vec![];
        pop_pending_steer(&mut json!({"pending_steer": "\u{1f}"}), &mut pending);
        drain_buffered_steer(|| Some("\u{1c}".into()), &mut pending);
        assert!(pending.is_empty());
    }

    #[test]
    fn preserve_unplaced_messages_and_limit_authorized_turns() {
        let mut result = json!({"pending_steer": "  first"});
        let queue = RefCell::new(vec![]);
        pop_pending_steer(&mut result, &mut queue.borrow_mut());
        assert!(result.get("pending_steer").is_none());
        drain_buffered_steer(|| Some("second".into()), &mut queue.borrow_mut());
        let take = || std::mem::take(&mut *queue.borrow_mut());
        let mut sent = vec![];
        let mut run = |text: &str| {
            sent.push(text.to_owned());
            queue.borrow_mut().push("left".into());
            true
        };
        assert_eq!(
            deliver_leftover_steers(take, Some(&mut run), |_| true, true, 99),
            3
        );
        assert_eq!(sent[0], "  first\nsecond");
        assert!(queue.borrow().is_empty());
        queue.borrow_mut().push("held".into());
        assert_eq!(deliver_leftover_steers(take, None, |_| true, true, 3), 0);
        queue.borrow_mut().push("refused".into());
        assert_eq!(
            deliver_leftover_steers(take, Some(&mut |_: &str| true), |_| false, true, 3),
            0
        );
    }
}
