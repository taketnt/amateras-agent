use super::turn_context::{reanchor_current_turn_user_idx, TurnContext};
use serde_json::{json, Value};

#[derive(Default)]
pub struct IterationState {
    pub api_calls: usize,
    pub retries: usize,
    pub restarts: usize,
    pub max_retries: usize,
    pub grace: bool,
    pub interrupted: bool,
    pub exit_reason: String,
    pub warning_injected: bool,
    pub route_binding: Option<(String, String)>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Break,
    Continue,
    Fallthrough,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Restart {
    Redirect,
    Compressed,
    Rebuilt,
    Length,
    None,
}
pub trait IterationHost {
    fn interrupt_reason(&self) -> Option<String>;
    fn review_budget_exhausted(&self) -> bool;
    fn consume(&mut self) -> bool;
    fn refund(&mut self);
    fn apply_pending_redirect(&mut self, ctx: &mut TurnContext);
    fn checkpoint(&mut self);
    fn step(&mut self, call: usize, tools: Vec<Value>);
    fn drain_steer(&mut self) -> Option<Value>;
    fn repair(&mut self, rows: &mut Vec<Value>);
    fn hand_back_redirect(&mut self);
    fn reference_only(&self, ctx: &TurnContext) -> bool;
    fn boost_output_cap(&mut self);
    fn persist(&mut self, ctx: &TurnContext);
}
pub fn previous_tool_round(messages: &[Value]) -> Vec<Value> {
    let Some(i) = messages.iter().rposition(|m| {
        m["role"] == "assistant" && m["tool_calls"].as_array().is_some_and(|a| !a.is_empty())
    }) else {
        return Vec::new();
    };
    let results = &messages[i + 1..];
    messages[i]["tool_calls"].as_array().into_iter().flatten().filter(|v|v.is_object()).map(|call|{
        let result=results.iter().take_while(|v|v["role"]=="tool").filter(|v|v["tool_call_id"]==call["id"])
            .last().map(|r|&r["content"]);
        json!({"name":call["function"]["name"],"arguments":call["function"]["arguments"],"result":result})
    }).collect()
}
pub fn inject_budget_warning(
    state: &mut IterationState,
    rows: &mut [Value],
    used: usize,
    maximum: usize,
    ratio: Option<f64>,
    kanban: bool,
) -> bool {
    let Some(ratio) = ratio.or_else(|| kanban.then_some(0.9)) else {
        return false;
    };
    if state.interrupted
        || state.warning_injected
        || maximum <= 1
        || maximum >= isize::MAX as usize
        || (used as f64) < (ratio * maximum as f64).min((maximum - 1) as f64)
    {
        return false;
    }
    let Some(row) = rows
        .last_mut()
        .filter(|r| r["role"] == "tool" && r["_db_persisted"] != true)
    else {
        return false;
    };
    let mut notice=format!("[SYSTEM NOTICE — iteration budget checkpoint] You have used {used} of {maximum} iterations. Checkpoint durable progress now, then continue the task; do not stop solely because of this warning.");
    if kanban {
        notice.push_str(" While tools are still available, call kanban_complete only if all task requirements are verified, or kanban_request_review if it is ready for review; otherwise persist a kanban_comment handoff and continue. A diff or commit alone is not completion evidence.");
    }
    let part = json!({"type":"text","text":notice});
    match &mut row["content"] {
        Value::String(s) => {
            s.push_str("\n\n");
            s.push_str(&notice);
        }
        Value::Array(a) => a.push(part),
        v @ Value::Null => *v = Value::Array(vec![part]),
        _ => return false,
    }
    state.warning_injected = true;
    true
}
pub fn begin_iteration(
    host: &mut impl IterationHost,
    state: &mut IterationState,
    ctx: &mut TurnContext,
) -> Action {
    host.apply_pending_redirect(ctx);
    host.checkpoint();
    if let Some(reason) = host.interrupt_reason() {
        state.interrupted = true;
        state.exit_reason = reason;
        return Action::Break;
    }
    if host.review_budget_exhausted() {
        state.exit_reason = "review_input_budget_exhausted".into();
        return Action::Break;
    }
    state.api_calls += 1;
    if !std::mem::take(&mut state.grace) && !host.consume() {
        state.exit_reason = "budget_exhausted".into();
        return Action::Break;
    }
    Action::Fallthrough
}
pub fn prepare_iteration(
    host: &mut impl IterationHost,
    state: &mut IterationState,
    ctx: &mut TurnContext,
    route_key: &str,
    cached_prompt: &str,
    budget: Option<(usize, usize, Option<f64>, bool)>,
) {
    if state
        .route_binding
        .as_ref()
        .is_some_and(|(id, route)| id == &ctx.turn_id && route != route_key)
        && !cached_prompt.is_empty()
    {
        ctx.active_system_prompt = cached_prompt.into();
    }
    state.route_binding = Some((ctx.turn_id.clone(), route_key.into()));
    host.step(state.api_calls, previous_tool_round(&ctx.messages));
    if has_live_tool_tail(&ctx.messages) {
        if let Some(row) = host.drain_steer() {
            ctx.messages.push(row);
        }
    }
    if let Some((used, max, ratio, kanban)) = budget {
        if host.interrupt_reason().is_none() {
            inject_budget_warning(state, &mut ctx.messages, used, max, ratio, kanban);
        }
    }
    host.repair(&mut ctx.messages);
    ctx.current_turn_user_idx =
        reanchor_current_turn_user_idx(&ctx.messages, &ctx.user_message, &ctx.turn_uid);
}
pub fn apply_retry_restarts(
    host: &mut impl IterationHost,
    state: &mut IterationState,
    ctx: &mut TurnContext,
    restart: Restart,
    has_response: bool,
) -> Action {
    if restart != Restart::Redirect {
        if let Some(reason) = host.interrupt_reason() {
            state.interrupted = true;
            state.exit_reason = reason;
            return Action::Break;
        }
    }
    match restart {
        Restart::Redirect | Restart::Rebuilt => {
            state.restarts += 1;
            if state.restarts > state.max_retries {
                state.exit_reason = if restart == Restart::Redirect {
                    host.hand_back_redirect();
                    "redirect_restart_limit_exceeded".into()
                } else {
                    "rebuilt_restart_limit_exceeded".into()
                };
                return Action::Break;
            }
            if restart == Restart::Rebuilt {
                ctx.preflight_compression_blocked = false;
            }
        }
        Restart::Length => {
            host.boost_output_cap();
            return Action::Continue;
        }
        Restart::None => {
            if !has_response {
                state.exit_reason = "all_retries_exhausted_no_response".into();
                host.persist(ctx);
                return Action::Break;
            }
            state.restarts = 0;
            return Action::Fallthrough;
        }
        Restart::Compressed => {
            state.retries += 1;
        }
    }
    if state.api_calls > 0 {
        state.api_calls -= 1;
        host.refund();
    }
    if restart == Restart::Compressed {
        if host.reference_only(ctx) {
            state.exit_reason = "compaction_handoff_not_actionable".into();
            return Action::Break;
        }
        ctx.current_turn_user_idx =
            reanchor_current_turn_user_idx(&ctx.messages, &ctx.user_message, &ctx.turn_uid);
    }
    Action::Continue
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new("AMATERAS_KANBAN_TASK", InputType::Text, None)]
};

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    pub struct IterationPrep {
        action: String,
        messages: serde_json::Value,
        request_logger: serde_json::Value,
        current_turn_user_idx: serde_json::Value,
        active_system_prompt: serde_json::Value => null,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    pub struct ApiCallAnnouncement {
        action: String,
        thinking_spinner: serde_json::Value,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    pub struct IterationStart {
        action: String,
        original_user_message: serde_json::Value,
        api_call_count: serde_json::Value,
        interrupted: serde_json::Value,
        _turn_exit_reason: serde_json::Value,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    pub struct RetryRestartVerdict {
        action: String,
        current_turn_user_idx: serde_json::Value,
        final_response: serde_json::Value,
        retry_count: serde_json::Value,
        restart_count: serde_json::Value,
        api_call_count: serde_json::Value,
        _preflight_compression_blocked: serde_json::Value,
        _turn_exit_reason: serde_json::Value,
    }
}

pub fn has_live_tool_tail(rows: &[Value]) -> bool {
    rows.iter()
        .rev()
        .take_while(|m| m["role"] == "tool")
        .any(|m| m["_projected_orphan"] != true)
}

crate::native::inputs::fields! {
    Message {
        content => "",
    }
    Msg {
        content,
        role,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    View {
        content,
    }
}

crate::native::inputs::assign! {
    Message {
        set_content ["content"],
    }
}

crate::native::inputs::checks! {
    Msg {
        role_is_user ["role"] eq => "user",
    }
}
