use super::turn_finite_completions::{finite_completion_note, CompletionHost, FiniteTurn};
use serde_json::{json, Value};

#[derive(Default)]
pub struct StopGateVerdict {
    pub continue_turn: bool,
    pub final_response: Option<String>,
    pub pending_verification_response: Option<String>,
    pub pending_verification_response_previewed: bool,
}
#[derive(Default)]
pub struct StopGates {
    pub lsp_notes: usize,
    pub finite: FiniteTurn,
    pub verification_nudges: usize,
    pub pre_verify_nudges: usize,
    pub kanban_nudges: usize,
}
pub trait StopHost: CompletionHost {
    fn settle_lsp(&mut self) -> Vec<String> {
        Vec::new()
    }
    fn verify_on_stop(&mut self, _attempt: usize) -> Option<String> {
        None
    }
    fn changed_paths(&self) -> Vec<String> {
        Vec::new()
    }
    fn max_pre_verify(&self) -> usize {
        0
    }
    fn pre_verify(&mut self, _answer: &str, _attempt: usize, _paths: &[String]) -> Option<String> {
        None
    }
    fn kanban(&mut self, _messages: &[Value], _attempt: usize) -> Option<String> {
        None
    }
    fn interim(&mut self, message: &mut Value);
    fn append(&mut self, messages: &mut Vec<Value>, message: Value) {
        messages.push(message);
    }
    fn flush_interim(&mut self, messages: &[Value]);
    fn publish(&mut self, messages: &[Value]);
    fn previewed(&self, text: &str) -> bool;
}

pub fn apply_stop_gates(
    host: &mut impl StopHost,
    state: &mut StopGates,
    mut final_msg: Value,
    messages: &mut Vec<Value>,
    mut verdict: StopGateVerdict,
    task: Option<&str>,
) -> StopGateVerdict {
    verdict.continue_turn = false;
    let answer = verdict.final_response.as_deref().unwrap_or_default();
    let notes = if state.lsp_notes < 3 {
        host.settle_lsp()
    } else {
        Vec::new()
    };
    let mut flag = "";
    let mut reason = "verification_required";
    let note = if !notes.is_empty() {
        state.lsp_notes += 1;
        format!("[System note: the language server reported problems in files you edited this turn, after those tool results had returned. Fix them if they are real, then give your final answer.]\n\n{}",notes.join("\n\n"))
    } else if let Some(text) = finite_completion_note(host, &mut state.finite, task) {
        reason = "background_completion_pending";
        text
    } else if let Some(text) = host
        .verify_on_stop(state.verification_nudges)
        .filter(|s| !s.is_empty())
    {
        state.verification_nudges += 1;
        flag = "_verification_stop_synthetic";
        text
    } else {
        let mut paths = host.changed_paths();
        paths.sort();
        paths.dedup();
        let pre = if !paths.is_empty() && state.pre_verify_nudges < host.max_pre_verify() {
            host.pre_verify(answer, state.pre_verify_nudges, &paths)
        } else {
            None
        };
        if let Some(text) = pre.filter(|s| !s.is_empty()) {
            state.pre_verify_nudges += 1;
            reason = "verify_hook_continue";
            flag = "_pre_verify_synthetic";
            text
        } else if let Some(text) = host
            .kanban(messages, state.kanban_nudges)
            .filter(|s| !s.is_empty())
        {
            state.kanban_nudges += 1;
            reason = "kanban_terminal_required";
            flag = "_kanban_stop_synthetic";
            text
        } else {
            return verdict;
        }
    };
    if !final_msg.is_object() {
        final_msg = json!({"role":"assistant","content":answer});
    }
    final_msg["finish_reason"] = json!(reason);
    if flag == "_kanban_stop_synthetic" {
        final_msg[flag] = json!(true);
        host.append(messages, final_msg);
        host.diagnostic("Kanban worker must complete, request review, or block before exiting.");
    } else {
        host.interim(&mut final_msg);
        let visible = final_msg["display_kind"] != "hidden";
        host.append(messages, final_msg);
        if visible {
            host.flush_interim(messages);
        }
    }
    let mut nudge = json!({"role":"user","content":note});
    if !flag.is_empty() {
        nudge[flag] = json!(true);
    }
    host.append(messages, nudge);
    host.publish(messages);
    verdict.continue_turn = true;
    verdict.pending_verification_response_previewed = host.previewed(answer);
    verdict.pending_verification_response = verdict.final_response.take();
    verdict
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new("AMATERAS_KANBAN_TASK", InputType::Text, None)]
};

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    StopGateVerdict {
        continue_turn,
        final_response,
        pending_verification_response,
        pending_verification_response_previewed,
    }
}

pub const MAX_LSP_TURN_END_NOTES: usize = 3;

crate::native::inputs::fields! {
    @module option_inputs;
    FinalMsg {
        display_kind,
    }
}

crate::native::inputs::assign! {
    FinalMsg {
        set_finish_reason ["finish_reason"],
        set_kanban_stop_synthetic ["_kanban_stop_synthetic"] => true,
    }
}

crate::native::inputs::checks! {
    FinalMsg {
        display_kind_is_hidden ["display_kind"] eq => "hidden",
    }
}
