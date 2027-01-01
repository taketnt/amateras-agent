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

pub fn may_run_steer_turns(result: &Value, kanban_task: Option<&str>) -> bool {
    kanban_task.is_none_or(|s| s.trim_matches(super::input_sanitize::whitespace).is_empty())
        && result.is_object()
        && !crate::native::json_truthy(&result["failed"])
}

pub fn report_undelivered_steers(steers: &[String], stderr: &mut impl Write) -> io::Result<()> {
    for steer in steers {
        writeln!(
            stderr,
            "amateras: /steer not delivered (the run ended first): {steer}"
        )?;
        stderr.flush()?;
    }
    Ok(())
}

pub trait SteerHost {
    fn take(&mut self) -> Vec<String>;
    /// Recheck permission for this literal message. A refusal does not consume it.
    fn authorize(&self, literal: &str) -> bool;
    /// Return whether a further follow-up is allowed after this turn.
    fn run_turn(&mut self, literal: &str) -> bool;
}

pub fn deliver_leftover_steers(
    host: &mut impl SteerHost,
    mut may_run: bool,
    limit: usize,
    stderr: &mut impl Write,
) -> io::Result<usize> {
    let mut ran = 0;
    while may_run && ran < limit.min(LEFTOVER_STEER_TURN_LIMIT) {
        let pending = host.take();
        if pending.is_empty() {
            return Ok(ran);
        }
        let literal = pending.join("\n");
        if !host.authorize(&literal) {
            report_undelivered_steers(&pending, stderr)?;
            return Ok(ran);
        }
        ran += 1;
        may_run = host.run_turn(&literal);
    }
    report_undelivered_steers(&host.take(), stderr)?;
    Ok(ran)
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

    struct Host(Vec<String>, Vec<String>);
    impl SteerHost for Host {
        fn take(&mut self) -> Vec<String> {
            std::mem::take(&mut self.0)
        }
        fn authorize(&self, _: &str) -> bool {
            true
        }
        fn run_turn(&mut self, text: &str) -> bool {
            self.1.push(text.into());
            self.0.push("left".into());
            true
        }
    }

    #[test]
    fn failed_turn_does_not_accept_followups() {
        assert!(!may_run_steer_turns(
            &serde_json::json!({"failed":"error"}),
            None
        ));
        let mut pending = vec![];
        pop_pending_steer(
            &mut serde_json::json!({"pending_steer":"\u{1f}"}),
            &mut pending,
        );
        drain_buffered_steer(|| Some("\u{1c}".into()), &mut pending);
        assert!(pending.is_empty());
    }

    #[test]
    fn preserve_unplaced_messages_and_limit_authorized_turns() {
        let mut result = json!({"pending_steer":"  first"});
        let mut host = Host(vec![], vec![]);
        pop_pending_steer(&mut result, &mut host.0);
        assert!(result.get("pending_steer").is_none());
        drain_buffered_steer(|| Some("second".into()), &mut host.0);
        assert!(!may_run_steer_turns(&result, Some("task")));
        let mut out = vec![];
        let count = deliver_leftover_steers(&mut host, true, 99, &mut out).unwrap();
        assert_eq!(count, 3);
        assert_eq!(host.1[0], "  first\nsecond");
        assert!(String::from_utf8(out).unwrap().ends_with("left\n"));
    }
}
