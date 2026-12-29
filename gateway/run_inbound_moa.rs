//! Bind an explicitly authorized one-turn preset. No provider calls or model selection by inference.
use super::{
    session_cli_turn::CliTurn,
    session_moa_turn::{admit_moa_turn, default_preset, moa_override},
    session_state::SessionState,
};
use serde_json::{json, Value};
#[derive(Debug, PartialEq, Eq)]
pub enum MoaAction {
    Usage,
    ManagedSession,
    DelegateToSink,
    Prepared,
    PreparedEvictCache,
    Refused,
}
pub enum Binding<'a> {
    CommandSink {
        managed: bool,
    },
    Viewer(&'a mut CliTurn),
    Admission,
    OneTurn {
        state: &'a mut SessionState,
        generation: u64,
    },
}
pub fn cmd_moa(
    event: &mut Value,
    config: &Value,
    binding: Binding<'_>,
    authorized: impl FnOnce(&str) -> bool,
) -> MoaAction {
    let text = event["text"].as_str().unwrap_or("").trim();
    let (command, payload) = text.split_once(char::is_whitespace).unwrap_or((text, ""));
    if !command.eq_ignore_ascii_case("/moa") || event["internal"] == true {
        return MoaAction::Refused;
    }
    let payload = payload.trim().to_owned();
    if payload.is_empty() {
        return MoaAction::Usage;
    }
    let preset = default_preset(config);
    if !authorized(preset) || config["moa"]["presets"].get(preset).is_none() {
        return MoaAction::Refused;
    }
    let result = match binding {
        Binding::CommandSink { managed } => {
            return if managed {
                MoaAction::ManagedSession
            } else {
                MoaAction::DelegateToSink
            }
        }
        Binding::Viewer(turn) => {
            let Some(id) = event["message_id"].as_str().filter(|s| !s.is_empty()) else {
                return MoaAction::Refused;
            };
            if !matches!(
                turn.rebind_model_override(id, &json!({"model":preset,"provider":"moa"})),
                Ok(true)
            ) {
                return MoaAction::Refused;
            }
            MoaAction::Prepared
        }
        Binding::Admission => {
            let platform = event["source"]["platform"]
                .as_str()
                .unwrap_or("")
                .to_owned();
            if admit_moa_turn(event, &platform, true, preset).is_err() {
                return MoaAction::Refused;
            }
            MoaAction::Prepared
        }
        Binding::OneTurn { state, generation } => {
            if generation != state.persistent.run_generation
                || state.conversation.one_turn_restore.is_some()
            {
                return MoaAction::Refused;
            }
            let Ok(value) = moa_override(preset) else {
                return MoaAction::Refused;
            };
            let old = state.conversation.model_override.replace(value);
            state.conversation.one_turn_restore = Some(old.unwrap_or(Value::Null));
            MoaAction::PreparedEvictCache
        }
    };
    event["text"] = Value::String(payload);
    result
}
