//! Read-only rollback advice. The session layer supplies the same live-user
//! projection used for resume, including composite compaction carriers.
use crate::agent::checkpoints::undo_hint::{undo_hint_payload, undo_span_start, UndoContext};
use serde_json::{json, Value};
use std::path::Path;

pub fn undone_span(
    before: &[Value],
    turns_undone: usize,
    user_turn: impl Fn(&Value) -> bool,
) -> Option<(&Value, &[Value])> {
    if turns_undone == 0 {
        return None;
    }
    let mut oldest = None;
    for (cut, row) in before
        .iter()
        .enumerate()
        .rev()
        .filter(|(_, row)| user_turn(row))
        .take(turns_undone)
    {
        oldest = Some((cut, row));
    }
    let (cut, row) = oldest?;
    let stamp = row.get("timestamp").filter(|stamp| !stamp.is_null())?;
    Some((stamp, &before[..cut]))
}

pub trait RollbackOwner {
    fn rollback_list(&self, session_id: &str, undo_since: f64) -> Result<Value, String>;
}

pub enum Source<'a> {
    Gateway {
        owner: &'a dyn RollbackOwner,
        session_id: &'a str,
    },
    Local {
        context: &'a UndoContext<'a>,
        cwd: &'a Path,
    },
}

pub fn undo_rollback_hint(
    source: Source<'_>,
    before: &[Value],
    turns_undone: usize,
    user_turn: impl Fn(&Value) -> bool,
) -> Option<String> {
    let (stamp, kept) = undone_span(before, turns_undone, user_turn)?;
    let since = undo_span_start(stamp, kept)?;
    let hint = match source {
        Source::Gateway { owner, session_id } => {
            let reply = owner.rollback_list(session_id, since).ok()?;
            reply.get("undo_hint")?.clone()
        }
        Source::Local { context, cwd } => {
            undo_hint_payload(Some(context), cwd, &json!(since), None)?
        }
    };
    let text = hint["text"].as_str().filter(|text| !text.is_empty())?;
    Some(format!("  {text}"))
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new("TERMINAL_CWD", InputType::Text, None)]
};

#[cfg(test)]
mod tests {
    use super::*;

    struct Owner(bool);
    impl RollbackOwner for Owner {
        fn rollback_list(&self, id: &str, since: f64) -> Result<Value, String> {
            assert_eq!(id, "current");
            assert_eq!(since, 11.0);
            if !self.0 {
                return Err("unsupported".into());
            }
            Ok(json!({"undo_hint":{"text":"use /rollback"}}))
        }
    }

    #[test]
    fn queued_prompts_and_old_owners() {
        let history = [
            json!({"role":"user","timestamp":1}),
            json!({"role":"assistant","timestamp":11}),
            json!({"role":"user","timestamp":10}),
            json!({"role":"user","display_kind":"hidden","timestamp":30}),
        ];
        let user = |row: &Value| row["role"] == "user" && row["display_kind"].is_null();
        assert!(undone_span(&history, 0, user).is_none());
        assert_eq!(undone_span(&history, 3, user).unwrap().1.len(), 0);
        for supported in [false, true] {
            let source = Source::Gateway {
                owner: &Owner(supported),
                session_id: "current",
            };
            let hint = undo_rollback_hint(source, &history, 1, user);
            assert_eq!(hint.as_deref(), supported.then_some("  use /rollback"));
        }
    }
}
