//! Interactive turn staging and settlement. The caller owns inference and cancellation.
use super::{
    cli_abandoned_turn::{
        adopt_turn_state, defer_message, deliver_leftover_steer, wait_for_abandoned_turn,
        AbandonedTurn, Conversation, TurnWorker,
    },
    cli_stream_mixin::CliStream,
    turn_exit::{turn_exit_code, CredentialFlags},
};
use crate::agent::think_scrubber::strip_think_blocks;
use serde_json::{json, Value};
use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProgramOutcome {
    Idle,
    Done,
    Error(String),
}

pub fn program_outcome(result: &Value) -> Option<ProgramOutcome> {
    if result.as_object()?.is_empty() {
        return None;
    }
    if result["interrupted"] == true {
        return Some(ProgramOutcome::Idle);
    }
    if result["failed"] == true {
        let error = result["error"].as_str().unwrap_or("");
        let kept = result["partial"] == true
            && result["final_response"]
                .as_str()
                .is_some_and(|s| !s.trim().is_empty() && s.trim() != error.trim());
        if !kept {
            return Some(ProgramOutcome::Error(error.to_string()));
        }
    }
    Some(ProgramOutcome::Done)
}

pub fn media_path_notes(audio: &[String], video: &[String]) -> String {
    audio
        .iter()
        .map(|p| format!("[The user attached an audio file at: {p}]"))
        .chain(
            video
                .iter()
                .map(|p| format!("[The user attached a video at: {p}]")),
        )
        .collect::<Vec<_>>()
        .join("\n")
}

pub struct TurnReport {
    pub outcome: Option<ProgramOutcome>,
    pub response: String,
    pub pending_message: Option<String>,
    pub show_interrupt_marker: bool,
    pub warnings: Vec<String>,
    pub steer_preview: Option<String>,
    pub exit_code: i32,
}

#[derive(Default)]
pub struct ChatTurn {
    staged: Option<(String, usize, Value)>,
    pub stream: CliStream,
    pub unsaved: Option<(String, Value)>,
}

impl ChatTurn {
    #[allow(clippy::too_many_arguments, clippy::result_unit_err)]
    pub fn wait_or_defer<W: TurnWorker>(
        &self,
        cli: &mut Conversation,
        pending: &mut Option<(AbandonedTurn, W)>,
        owner: u64,
        config: &Value,
        timeout: Duration,
        text: String,
        images: &[Value],
        voice: bool,
    ) -> Result<String, ()> {
        if self.staged.is_some() || !wait_for_abandoned_turn(cli, pending, owner, config, timeout) {
            defer_message(cli, text, images, voice);
            return Err(());
        }
        Ok(text)
    }

    pub fn stage_user_message(
        &mut self,
        cli: &mut Conversation,
        content: Value,
        timestamp: f64,
    ) -> Result<(), &'static str> {
        if self.staged.is_some() || cli.session_id.is_empty() || !timestamp.is_finite() {
            return Err("turn already active or missing session metadata");
        }
        if !content.is_string() && !content.is_array() {
            return Err("expected user text or content blocks");
        }
        self.stream.reset_stream_state();
        let row = json!({"role":"user","content":content,"timestamp":timestamp});
        self.staged = Some((cli.session_id.clone(), cli.history.len(), row.clone()));
        cli.history.push(row);
        Ok(())
    }

    fn check_owner(&self, cli: &Conversation) -> Result<(), &'static str> {
        let (sid, index, row) = self.staged.as_ref().ok_or("no staged message")?;
        if sid != &cli.session_id || cli.history.get(*index) != Some(row) {
            return Err("session or staged turn has changed");
        }
        Ok(())
    }

    pub fn cancel_before_dispatch(&mut self, cli: &mut Conversation) -> Result<(), &'static str> {
        self.check_owner(cli)?;
        if self
            .staged
            .as_ref()
            .is_some_and(|(_, i, _)| *i + 1 != cli.history.len())
        {
            return Err("history has advanced");
        }
        cli.history.pop();
        self.staged = None;
        Ok(())
    }

    pub fn settle(
        &mut self,
        cli: &mut Conversation,
        result: &mut Value,
        live_session: Option<&str>,
        interrupt: Option<&str>,
        config: &Value,
        paint: impl FnMut(&str),
    ) -> Result<TurnReport, &'static str> {
        self.check_owner(cli)?;
        if !result.is_object()
            || result
                .get("messages")
                .is_some_and(|m| !m.is_null() && !m.is_array())
        {
            return Err("invalid turn result");
        }
        self.stream.stream_delta(None, paint);
        adopt_turn_state(cli, result, live_session, config);
        self.staged = None;
        let outcome = program_outcome(result);
        let response = strip_think_blocks(result["final_response"].as_str().unwrap_or_default());
        let interrupted = result["interrupted"] == true;
        let pending = if interrupted {
            result["interrupt_message"]
                .as_str()
                .filter(|s| !s.is_empty())
                .or(interrupt)
        } else {
            interrupt
        }
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
        let mut warning = result["storage_warning"].as_str().filter(|s| !s.is_empty());
        if !matches!(&result["unsaved"], Value::Null | Value::Bool(false))
            && result["unsaved"] != ""
        {
            self.unsaved = Some((cli.session_id.clone(), result["unsaved"].clone()));
            warning = warning.or_else(|| result["warning"].as_str());
        }
        let warnings = [warning, result["steer_notice"].as_str()]
            .into_iter()
            .flatten()
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect();
        Ok(TurnReport {
            outcome,
            warnings,
            show_interrupt_marker: interrupted && !response.is_empty() && pending.is_some(),
            pending_message: pending,
            response,
            exit_code: turn_exit_code(result, false, CredentialFlags::default()),
            steer_preview: deliver_leftover_steer(cli, result),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_is_success_only_for_distinct_text() {
        let mut result =
            json!({"failed":true,"partial":true,"error":"error","final_response":" error "});
        assert_eq!(
            program_outcome(&result),
            Some(ProgramOutcome::Error("error".into()))
        );
        result["final_response"] = json!("kept");
        assert_eq!(program_outcome(&result), Some(ProgramOutcome::Done));
        result["interrupted"] = json!(true);
        assert_eq!(program_outcome(&result), Some(ProgramOutcome::Idle));
    }

    #[test]
    fn late_completion_does_not_replace_a_new_session() {
        let mut cli = Conversation {
            session_id: "one".into(),
            ..Default::default()
        };
        let mut turn = ChatTurn::default();
        turn.stage_user_message(&mut cli, json!("hello"), 1.0)
            .unwrap();
        cli.session_id = "two".into();
        assert!(turn
            .settle(
                &mut cli,
                &mut json!({"messages":[]}),
                None,
                None,
                &Value::Null,
                |_| {}
            )
            .is_err());
        assert_eq!(cli.history.len(), 1);
    }
}
