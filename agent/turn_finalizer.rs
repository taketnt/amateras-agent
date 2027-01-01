//! Ordered turn finalization. The host supplies session-scoped lifecycle services.
use serde_json::{json, Value};
pub const HELD_TRANSFORM_FAILED_REPLY: &str =
    "This reply was withheld: the plugin that rewrites replies in this session failed.";

#[derive(Default)]
pub struct Turn {
    pub id: String,
    pub messages: Vec<Value>,
    pub final_response: Option<String>,
    pub exit_reason: String,
    pub api_calls: usize,
    pub max_iterations: usize,
    pub budget_exhausted: bool,
    pub interrupted: bool,
    pub failed: bool,
    pub verification: Option<String>,
    pub verification_previewed: bool,
    pub streamed: String,
    pub hold_stream: bool,
    pub response_previewed: bool,
    pub reused_text: Option<String>,
    pub persistence_disabled: bool,
    pub metadata: Value,
}
#[derive(Clone, Copy)]
pub enum Stage {
    BudgetExhausted,
    RestoreCorrections,
    RollbackDisplay,
    FinishMetrics,
    StartTitle,
    SaveTrajectory,
    CleanupResources,
    DropEmptyScaffolding,
    CloseInterruptedTools,
    OverrideUserMessage,
    FlushUsage,
    PublishMessages,
    PostOutput,
    ScorePreviousOffer,
    NotifyContext,
    EndVoice,
    MirrorMemory,
    BackgroundReview,
    SettleTitle,
    PrepareCompaction,
    FinishSession,
    Reset,
}
pub trait FinalizerHost {
    /// Stages operating on external resources are fallible and independent.
    fn stage(&mut self, stage: Stage, turn: &mut Turn) -> Result<(), &'static str>;
    fn persist(&mut self, turn: &mut Turn) -> Result<(), &'static str>;
    fn transform(
        &mut self,
        turn_id: &str,
        text: &str,
        held: bool,
    ) -> Result<Option<String>, &'static str>;
    fn explain(&self, reason: &str) -> Option<String>;
    fn fence(&self, text: &str) -> String;
    fn stamp(&mut self, message: &mut Value);
    fn settle_steer(&mut self) -> (Option<Value>, bool);
    /// Only an already authorized summary may be returned. No model dispatch here.
    fn budget_summary(&mut self, _turn: &mut Turn) -> Option<String> {
        None
    }
}
fn failure(reason: &str) -> Option<(&'static str, bool, bool)> {
    let prefix = reason.split(['(', ':']).next().unwrap_or_default();
    Some(match prefix {
        "empty_response_exhausted" => ("empty_response", true, false),
        "all_retries_exhausted_no_response" => ("server_error", true, true),
        "pending_tool_result" | "repeated_outer_errors" | "error_near_max_iterations" => {
            ("loop_error", true, true)
        }
        "interpreter_shutdown" => ("interpreter_shutdown", false, true),
        "local_processing_error" => ("loop_error", false, false),
        "context_compression_timeout"
        | "context_compression_exhausted"
        | "ollama_runtime_context_too_small" => ("context_overflow", false, true),
        "redirect_restart_limit_exceeded" | "rebuilt_restart_limit_exceeded" => {
            ("loop_error", true, false)
        }
        _ => return None,
    })
}
fn visible(v: &Value) -> bool {
    if let Some(text) = v.as_str() {
        return !text.trim().is_empty();
    }
    v.as_array().is_some_and(|a| {
        a.iter().any(|p| {
            p.as_str()
                .or_else(|| p["text"].as_str())
                .is_some_and(|v| !v.trim().is_empty())
        })
    })
}
pub fn last_turn_reasoning(messages: &[Value]) -> Option<&Value> {
    messages
        .iter()
        .rev()
        .take_while(|m| m["role"] != "user")
        .find(|m| m["role"] == "assistant" && !m["reasoning"].is_null() && m["reasoning"] != "")
        .map(|m| &m["reasoning"])
}
fn rewrite_tail(turn: &mut Turn, raw: &str, output: &str) {
    let Some(tail) = turn.messages.last_mut() else {
        return;
    };
    if tail["role"] != "assistant" || tail["content"] != raw || tail["_db_persisted"] == true {
        return;
    }
    if tail["display_kind"] == "hidden" && turn.hold_stream {
        if let Some(map) = tail.as_object_mut() {
            map.remove("display_kind");
            if raw != output {
                map.entry("api_content").or_insert(json!(raw));
            }
        }
    }
    tail["content"] = json!(output);
}
#[derive(Default)]
pub struct OutputTransform {
    recorded: Option<String>,
    transformed: bool,
    original: Option<String>,
}
impl OutputTransform {
    pub fn apply(
        &mut self,
        host: &mut impl FinalizerHost,
        id: &str,
        text: &str,
        held: bool,
    ) -> String {
        if self.recorded.as_deref() == Some(id) || text.is_empty() {
            return text.into();
        }
        let answer = match host.transform(id, text, held) {
            Ok(v) => v.filter(|s| !s.is_empty()),
            Err(_) if held => Some(HELD_TRANSFORM_FAILED_REPLY.into()),
            Err(_) => None,
        };
        self.recorded = Some(id.into());
        self.transformed = answer.is_some();
        self.original = (self.transformed && !held).then(|| text.to_owned());
        answer.unwrap_or_else(|| text.into())
    }
    pub fn settle_held_final(
        &mut self,
        host: &mut impl FinalizerHost,
        id: &str,
        result: &mut Value,
    ) {
        if self.recorded.as_deref() == Some(id) {
            return;
        }
        let Some(raw) = result["final_response"].as_str().filter(|s| !s.is_empty()) else {
            return;
        };
        let text = self.apply(host, id, raw, true);
        if result["error"] == raw {
            result["error"] = json!(text);
        }
        result["final_response"] = json!(text);
        result["response_transformed"] = json!(self.transformed);
        result["pre_transform_response"] = Value::Null;
    }
}
pub fn fence_result_reply(result: &mut Value, host: &impl FinalizerHost) {
    for key in ["final_response", "pre_transform_response"] {
        if let Some(raw) = result[key].as_str() {
            let clean = host.fence(raw);
            if key == "final_response" && result["error"] == raw {
                result["error"] = json!(clean);
            }
            result[key] = json!(clean);
        }
    }
}

pub fn finalize_turn(
    host: &mut impl FinalizerHost,
    mut turn: Turn,
    transform: &mut OutputTransform,
) -> Value {
    let mut errors = Vec::new();
    macro_rules! stage {
        ($name:ident) => {
            if let Err(label) = host.stage(Stage::$name, &mut turn) {
                errors.push(label);
            }
        };
    }
    let vetoed = turn.exit_reason == "blocked_by_plugin_pre_llm_call";
    let mut preserved = false;
    if turn.budget_exhausted || turn.api_calls >= turn.max_iterations {
        if turn.final_response.is_none()
            && !turn.interrupted
            && !turn.failed
            && matches!(
                turn.exit_reason.as_str(),
                "" | "unknown" | "budget_exhausted"
            )
        {
            turn.exit_reason = format!(
                "max_iterations_reached({}/{})",
                turn.api_calls, turn.max_iterations
            );
            if let Some(answer) = turn.verification.take().filter(|s| !s.is_empty()) {
                preserved = true;
                if turn.verification_previewed {
                    turn.response_previewed = true;
                    turn.reused_text = Some(answer.clone());
                }
                turn.final_response = Some(answer);
            } else {
                turn.final_response = host.budget_summary(&mut turn);
            }
        }
        stage!(BudgetExhausted);
    }
    stage!(RestoreCorrections);
    if turn
        .final_response
        .as_deref()
        .unwrap_or_default()
        .is_empty()
        && !turn.interrupted
        && turn.streamed.trim().is_empty()
        && turn.exit_reason != "session_persistence_failed"
        && turn
            .messages
            .iter()
            .rev()
            .take_while(|m| m["role"] == "tool")
            .any(|m| m["_projected_orphan"] != true)
    {
        turn.exit_reason = "pending_tool_result".into();
        turn.failed = true;
        turn.final_response=Some(host.explain(&turn.exit_reason).filter(|s|!s.is_empty()).unwrap_or_else(||
            "No reply: the turn stopped while a tool result was still pending. Send 'continue' to let the model summarize.".into()));
    }
    let exit = if turn.interrupted {
        None
    } else {
        failure(&turn.exit_reason)
    };
    if exit.is_some_and(|(_, _, fails)| fails) {
        turn.failed = true;
    }
    let completed = turn.final_response.is_some()
        && !turn.failed
        && !turn.interrupted
        && (turn.api_calls < turn.max_iterations || turn.exit_reason.starts_with("text_response("));
    if turn.interrupted && turn.metadata["received_provider_response"] != true {
        stage!(RollbackDisplay);
    }
    stage!(FinishMetrics);
    stage!(StartTitle);
    stage!(SaveTrajectory);
    stage!(CleanupResources);
    stage!(DropEmptyScaffolding);
    turn.messages.retain(|m| {
        m["_verification_stop_synthetic"] != true && m["_pre_verify_synthetic"] != true
    });
    let recovered = !turn.interrupted
        && !turn.failed
        && !turn.streamed.trim().is_empty()
        && turn
            .final_response
            .as_deref()
            .unwrap_or_default()
            .trim()
            .is_empty();
    if recovered {
        turn.final_response = Some(turn.streamed.trim().to_owned());
    }
    if turn.interrupted {
        stage!(CloseInterruptedTools);
    } else if let Some(raw) = turn.final_response.clone().filter(|s| !s.is_empty()) {
        let answer = transform.apply(host, &turn.id, &raw, turn.hold_stream);
        rewrite_tail(&mut turn, &raw, &answer);
        if let Some(tail) = turn
            .messages
            .last_mut()
            .filter(|m| m["role"] == "assistant")
        {
            if !visible(&tail["content"])
                && (recovered || tail["tool_calls"].as_array().is_some_and(|v| !v.is_empty()))
            {
                tail["content"] = json!(answer);
                if let Some(map) = tail.as_object_mut() {
                    map.remove("_db_persisted");
                }
                host.stamp(tail);
            }
        } else {
            let mut row = json!({"role":"assistant","content":answer});
            host.stamp(&mut row);
            turn.messages.push(row);
        }
        turn.final_response = Some(answer);
    }
    stage!(OverrideUserMessage);
    stage!(FlushUsage);
    let saved = if turn.persistence_disabled {
        Ok(())
    } else {
        host.persist(&mut turn)
    };
    stage!(PublishMessages);
    if !turn.interrupted {
        let text = turn.final_response.as_deref().unwrap_or_default().trim();
        let empty = matches!(text, "" | "(empty)");
        let fragment = !preserved
            && !turn.exit_reason.starts_with("text_response")
            && turn.exit_reason != "fallback_prior_turn_content"
            && text.chars().count() <= 24
            && !text.ends_with(['.', '!', '?', '。', '！', '？', '\u{60}', ')']);
        if empty || fragment || turn.exit_reason == "partial_stream_recovery" {
            if let Some(note) = host.explain(&turn.exit_reason).filter(|s| !s.is_empty()) {
                turn.final_response = Some(if empty {
                    note
                } else {
                    format!("{text}\n\n{note}")
                });
            }
        }
    }
    if !turn.interrupted
        && turn
            .final_response
            .as_deref()
            .is_some_and(|s| !s.is_empty())
    {
        let answer = turn.final_response.as_deref().unwrap_or_default();
        turn.final_response = Some(transform.apply(host, &turn.id, answer, turn.hold_stream));
        if !turn.persistence_disabled {
            stage!(PostOutput);
        }
    } else {
        stage!(ScorePreviousOffer);
    }
    stage!(NotifyContext);
    let reused = turn.final_response.as_ref().is_some_and(|s| !s.is_empty())
        && turn.final_response == turn.reused_text;
    let mut result = json!({
        "final_response":turn.final_response,"last_reasoning":last_turn_reasoning(&turn.messages),
        "api_calls":turn.api_calls,"completed":completed,"turn_exit_reason":turn.exit_reason,
        "failed":turn.failed,"partial":false,"interrupted":turn.interrupted,
        "response_transformed":transform.recorded.as_ref()==Some(&turn.id)&&transform.transformed,
        "response_previewed":turn.response_previewed,"response_reused":reused,"pre_transform_response":null
    });
    if !turn.hold_stream && transform.recorded.as_ref() == Some(&turn.id) {
        result["pre_transform_response"] = json!(transform.original);
    }
    for key in [
        "model",
        "provider",
        "base_url",
        "session_id",
        "served_model",
        "service_tier",
        "guardrail",
        "input_tokens",
        "output_tokens",
        "cache_read_tokens",
        "cache_write_tokens",
        "reasoning_tokens",
        "prompt_tokens",
        "completion_tokens",
        "total_tokens",
        "estimated_cost_usd",
        "cost_status",
        "cost_source",
        "last_prompt_tokens",
    ] {
        if let Some(value) = turn.metadata.get(key) {
            result[key] = value.clone();
        }
    }
    if turn.failed && turn.exit_reason == "session_persistence_failed" {
        let cause = saved
            .err()
            .or_else(|| turn.metadata["persistence_error"].as_str())
            .unwrap_or("unknown");
        result["failure_reason"] = json!(format!("session_persistence_failed:{cause}"));
        result["tools_may_have_run"] = json!(turn.metadata["tools_may_have_run"] == true);
        result["error"] = json!(turn
            .final_response
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or("Session storage could not be written."));
    } else {
        if let Some((reason, retryable, _)) = exit {
            result["failure_reason"] = json!(reason);
            result["failure_retryable"] = json!(retryable);
            if turn.failed {
                result["error"] =
                    json!(turn.final_response.as_deref().unwrap_or(&turn.exit_reason));
            }
        }
        if let Err(cause) = saved {
            result["unsaved"] = json!(cause);
            result["warning"] = json!("The reply could not be saved to the session.");
        }
    }
    if turn.interrupted && turn.metadata["interrupt_message"].is_string() {
        result["interrupt_message"] = turn.metadata["interrupt_message"].clone();
    }
    let (leftover, stopped) = host.settle_steer();
    if let Some(v) = leftover {
        result["pending_steer"] = v;
    }
    stage!(EndVoice);
    if !vetoed {
        stage!(MirrorMemory);
        if !turn.interrupted
            && turn.final_response.as_ref().is_some_and(|v| !v.is_empty())
            && turn.metadata["skip_background_review"] != true
            && (turn.metadata["review_memory"] == true || turn.metadata["review_skills"] == true)
        {
            stage!(BackgroundReview);
        }
    }
    stage!(SettleTitle);
    if !vetoed && !turn.interrupted && !stopped {
        stage!(PrepareCompaction);
    }
    if !turn.persistence_disabled {
        stage!(FinishSession);
    }
    stage!(Reset);
    result["messages"] = Value::Array(turn.messages);
    if !errors.is_empty() {
        result["cleanup_errors"] = json!(errors);
    }
    fence_result_reply(&mut result, host);
    result
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new("AMATERAS_KANBAN_TASK", InputType::Text, None)]
};

pub fn matches_sentence_end(value: &str) -> bool {
    matches!(value, "." | "!" | "?" | "。" | "！" | "？" | "`" | ")")
}

crate::native::inputs::fields! {
    Msg {
        content,
        reasoning,
        role,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Result {
        error,
        failure_reason || "",
        final_response,
    }
}

crate::native::inputs::required! {
    Msg {
        reasoning,
    }
    Result {
        messages,
        tools_may_have_run,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Tail {
        content,
        display_kind,
        role,
    }
}

crate::native::inputs::assign! {
    Result {
        set_cleanup_errors ["cleanup_errors"],
        set_error ["error"],
        set_failure_reason ["failure_reason"],
        set_guardrail ["guardrail"],
        set_interrupt_message ["interrupt_message"],
        set_pending_steer ["pending_steer"],
        set_tools_may_have_run ["tools_may_have_run"],
        set_unsaved ["unsaved"],
    }
    Tail {
        set_content ["content"],
    }
}

crate::native::inputs::checks! {
    Msg {
        has_reasoning ["reasoning"] truthy,
        role_is_assistant ["role"] eq => "assistant",
        role_is_not_assistant ["role"] ne => "assistant",
        role_is_user ["role"] eq => "user",
    }
    Tail {
        display_kind_is_hidden ["display_kind"] eq => "hidden",
        role_is_assistant ["role"] eq => "assistant",
    }
}

crate::native::inputs::normalized! {
    Msg {
        content_strip ["content"] trim false false,
    }
}
