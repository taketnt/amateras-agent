use crate::{agent::conversation_loop::run_conversation, tools::todo_tool::TodoStore, Provider};
use serde_json::Value;
/// Lifecycle of a local tool that has passed validation and approval.
/// Observers never receive the arguments or the result body.
pub(crate) trait LocalToolObserver: Send + Sync {
    fn started(&self, id: &str, name: &str);
    fn completed(&self, id: &str, name: &str, duration: std::time::Duration, failed: bool);
}

#[derive(Default)]
pub struct Agent {
    pub(crate) reply_policy: crate::agent::redact_phone_policy::ReplyPolicy,
    pub(crate) tool_observer: Option<std::sync::Arc<dyn LocalToolObserver>>,
    pub(crate) stream_probe: crate::agent::chat_completion_stream_monitor::ProbeWindow,
    pub plugin_notices: crate::agent::plugin_live_notes::Notices,
    pub pause_boundary: Option<crate::agent::estop::Boundary>,
    pub interrupts: std::sync::Arc<crate::agent::interrupt_control::InterruptControl>,
    pub usage: crate::agent::turn_usage::SessionUsage,
    pub turn_summary: crate::agent::turn_summary::TurnSummaryCollector,
    pub(crate) retry_receipts: crate::agent::turn_retry_receipt::TurnReceipts,
    pub(crate) last_retry_receipts: Vec<Value>,
    pub(crate) provider_failures: Vec<Value>,
    pub tool_tally: crate::agent::turn_tool_tally::ToolTally,
    pub guardrails: crate::agent::tool_guardrails::ToolCallGuardrailController,
    pub approvals: crate::approval::gate::Gate,
    pub todos: TodoStore,
    pub(crate) history: Vec<Value>,
    pub(crate) registered: Option<crate::agent::turn_tool_round::RegisteredTools>,
    pub(crate) result_policy: Option<crate::tools::results::ResultPolicy>,
}
impl Agent {
    pub(crate) fn check_paused(&self) -> Result<(), String> {
        if let Some(boundary) = &self.pause_boundary {
            return boundary.check();
        }
        Ok(())
    }
    /// Diagnostics for the last completed or stopped turn. No message text.
    pub fn retry_receipts(&self) -> &[Value] {
        &self.last_retry_receipts
    }
    /// Normalized failure decisions for the last turn, excluding provider text.
    pub fn provider_failures(&self) -> &[Value] {
        &self.provider_failures
    }
    /// Applies to new assistant replies only. Never stored with the conversation.
    pub fn set_reply_policy(&mut self, policy: crate::agent::redact_phone_policy::ReplyPolicy) {
        self.reply_policy = policy;
    }
    /// Affects outgoing tool results only. Local recovery history is unchanged.
    pub fn set_result_policy(&mut self, policy: Option<crate::tools::results::ResultPolicy>) {
        self.result_policy = policy;
    }
    pub fn result_store(&self) -> Option<crate::tools::results::ResultStore<'_>> {
        self.result_policy.as_ref().map(|p| p.store())
    }
    pub fn model_history(&self) -> Result<std::borrow::Cow<'_, [Value]>, String> {
        let replay = crate::session_rules::tool_result_order::replay(self.history());
        match &self.result_policy {
            Some(policy) => policy
                .project_registered(&replay, self.registered.as_ref())
                .map(std::borrow::Cow::Owned)
                .map_err(|_| "tool result projection failed".to_owned()),
            None => Ok(replay),
        }
    }
    /// Replace the default local tool set with a host-selected session catalog.
    pub fn set_registered_tools(
        &mut self,
        tools: Option<crate::agent::turn_tool_round::RegisteredTools>,
    ) {
        self.registered = tools;
    }
    /// Discovery totals for the active or most recent turn.
    pub fn tool_search_usage(&self) -> Option<crate::tools::deferral::SearchUsage> {
        self.registered.as_ref()?.search_usage()
    }
    pub fn registered_definitions(&self) -> Option<&[Value]> {
        self.registered.as_ref().map(|r| r.definitions())
    }
    pub fn history(&self) -> &[Value] {
        &self.history
    }
    pub fn turn(
        &mut self,
        prompt: &str,
        provider: &mut impl Provider,
        budget: usize,
    ) -> Result<String, String> {
        run_conversation(self, prompt, provider, budget)
    }
}

impl Agent {
    pub fn turn_with_compaction(
        &mut self,
        prompt: &str,
        provider: &mut impl Provider,
        budget: usize,
        compression: &mut crate::agent::conversation_compression::Compression<'_>,
    ) -> Result<String, String> {
        crate::agent::conversation_loop::run_with_compaction(
            self,
            prompt,
            provider,
            budget,
            None,
            Some(compression),
        )
    }
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[
        Input::new("AMATERAS_API_CALL_STALE_TIMEOUT", InputType::Number, None),
        Input::new("AMATERAS_API_TIMEOUT", InputType::Number, Some("1800.0")),
        Input::new("TERMINAL_ENV", InputType::Text, None),
    ]
};

/// All deadlines are seconds. The host takes one snapshot for a physical
/// request, so a profile switch cannot change a retry in progress.
pub struct WaitPolicy<'a> {
    pub timeouts: crate::hermes_cli::timeouts::Timeouts<'a>,
    pub env: &'a std::collections::BTreeMap<String, String>,
    pub transport: crate::agent::process_transport::Transport,
    pub remaining: Option<f64>,
    pub codex_responses: bool,
    pub openai_codex_backend: bool,
    pub reasoning: &'a Value,
}
impl WaitPolicy<'_> {
    pub(crate) fn seconds(&self, key: &str) -> Option<f64> {
        self.env
            .get(key)?
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|s| s.is_finite())
    }
    pub(crate) fn effort_floor(&self) -> f64 {
        if self.codex_responses
            && crate::agent::reasoning_effort::high_effort_enabled(self.reasoning)
        {
            crate::agent::chat_completion_helpers::HIGH_EFFORT_SILENCE_FLOOR_SECONDS
        } else {
            0.
        }
    }
    pub fn stream_stale(&self, request: &Value) -> f64 {
        use crate::agent::chat_completion_helpers::{cap_to_run_budget, cloud_stale_timeout};
        if let Some(s) = self.timeouts.get_provider_stale_timeout() {
            return s;
        }
        if let Some(base) = self
            .seconds("AMATERAS_STREAM_STALE_TIMEOUT")
            .filter(|v| *v > 0.)
        {
            return cloud_stale_timeout(base, request);
        }
        if crate::agent::process_transport::waits_like_local(self.transport) {
            return self.timeouts.local_stale(self.env);
        }
        let base = self
            .timeouts
            .get_provider_default_stale_timeout(false)
            .unwrap_or(180.);
        cap_to_run_budget(cloud_stale_timeout(base, request), self.remaining)
    }
    pub fn non_stream_stale(&self, request: &Value) -> Result<f64, String> {
        use crate::agent::{
            chat_completion_helpers::{cap_to_run_budget, estimate_request_context_tokens},
            output_budget_timeout::output_budget_stale_multiplier,
            process_transport::implicit_non_stream_stale_timeout,
            reasoning_timeouts::get_reasoning_stale_timeout_floor,
        };
        if let Some(s) = self.timeouts.get_provider_stale_timeout() {
            return Ok(s);
        }
        if self.env.contains_key("AMATERAS_API_CALL_STALE_TIMEOUT") {
            return self
                .seconds("AMATERAS_API_CALL_STALE_TIMEOUT")
                .ok_or_else(|| "invalid AMATERAS_API_CALL_STALE_TIMEOUT".into());
        }
        let provider = self.timeouts.get_provider_default_stale_timeout(false);
        let floor = self
            .timeouts
            .model
            .and_then(get_reasoning_stale_timeout_floor);
        let base = provider.into_iter().chain(floor).reduce(f64::max);
        let request_timeout = self
            .timeouts
            .get_provider_request_timeout(false)
            .or_else(|| self.seconds("AMATERAS_API_TIMEOUT"))
            .unwrap_or(1800.);
        if let Some(t) = implicit_non_stream_stale_timeout(
            self.transport,
            base.is_none(),
            false,
            provider,
            request_timeout,
            self.remaining,
        ) {
            return Ok(t);
        }
        let tier = match estimate_request_context_tokens(request) {
            100001.. => 240.,
            50001.. => 150.,
            _ => 0.,
        };
        let t = base.unwrap_or(90.).max(tier).max(self.effort_floor())
            * output_budget_stale_multiplier(request) as f64;
        Ok(cap_to_run_budget(t, self.remaining))
    }
}

pub fn matches_basic_toolsets(value: &str) -> bool {
    matches!(
        value,
        "web" | "terminal" | "vision" | "creative" | "reasoning"
    )
}

pub fn matches_composite_toolsets(value: &str) -> bool {
    matches!(
        value,
        "research" | "development" | "analysis" | "content_creation" | "full_stack"
    )
}

crate::native::inputs::fields! {
    ApiKwargs {
        inference_config ["inferenceConfig"],
    }
    Kwargs {
        explicit,
        focus,
        requeue_attempts ["_requeue_attempts"] => 0,
        task_cfg,
    }
    Msg {
        codex_reasoning_items,
        reasoning,
        reasoning_content,
        reasoning_details,
        role,
        thinking_prefill ["_thinking_prefill"],
        tool_calls,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Block {
        text => "",
        type_field ["type"],
    }
    Data {
        revision => 1,
    }
    Item {
        type_field ["type"],
    }
}

pub const MAX_TOOL_WORKERS: usize = 8;

crate::native::inputs::required! {
    Data {
        todos,
    }
    Info {
        available,
        description,
        includes,
        requirements,
        resolved_tools,
        tool_count,
    }
    Result {
        api_calls,
        completed,
        final_response,
        messages,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Base {
        ollama ["ollama"],
        ollama_com ["ollama.com"],
    }
    Data {
        todos ["todos"],
    }
    ModelLower {
        glm ["glm"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Msg {
        reasoning_content_or_reasoning ["reasoning_content", "reasoning"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    AssistantMsg {
        tool_calls,
    }
    Fn {
        name => "",
    }
    FunctionArgs {
        action,
        context,
        goal,
        images,
        max_iterations,
        message,
        role,
        subagent_id,
        tasks,
    }
    Inference {
        max_tokens ["maxTokens"],
    }
    Prior {
        role,
    }
    Tc {
        function,
    }
}

crate::native::inputs::edits! {
    Msg {
        pop_codex_reasoning_items remove ["codex_reasoning_items"] => null,
    }
}

crate::native::inputs::assign! {
    InitKwargs {
        set_session_db ["session_db"],
    }
    Kwargs {
        set_media ["media"],
    }
    Origin {
        set_profile ["profile"],
        set_user_id_alt ["user_id_alt"],
    }
}

crate::native::inputs::checks! {
    Kwargs {
        focus_is_not_null ["focus"] ne => null,
        has_explicit ["explicit"] truthy,
    }
    Msg {
        has_thinking_prefill ["_thinking_prefill"] truthy,
        role_is_not_assistant ["role"] ne => "assistant",
        role_is_not_tool ["role"] ne => "tool",
    }
}
