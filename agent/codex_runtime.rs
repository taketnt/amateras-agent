//! Explicit, transport-free CLI app-server requests. No automatic retries or fallback turns.
use super::{
    codex_responses_adapter::cli_text_input, codex_runtime_history_seed::render_history_seed,
};
use serde_json::{json, Value};

pub type RequestResult<T> = Result<T, &'static str>;
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Identity {
    pub session_id: String,
    pub profile: String,
    pub cwd: String,
    pub developer_instructions: String,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Thread {
    pub identity: Identity,
    pub thread_id: String,
    pub generation: u64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    Reuse,
    Resume,
    Fresh,
    RequiresConfirmation,
}
fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 256
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b))
}
pub fn restoration(
    identity: &Identity,
    thread: Option<&Thread>,
    live: bool,
    generation: u64,
) -> Decision {
    match thread {
        None => Decision::Fresh,
        Some(t)
            if t.identity != *identity || t.generation != generation || !valid_id(&t.thread_id) =>
        {
            Decision::RequiresConfirmation
        }
        Some(_) if live => Decision::Reuse,
        Some(_) => Decision::Resume,
    }
}
pub fn wire_model(model: &str) -> RequestResult<&str> {
    let model = model.trim();
    let slug = model
        .strip_prefix("openai-codex/")
        .or_else(|| model.strip_prefix("openai/"))
        .unwrap_or(model);
    let slug = slug.strip_suffix("-900k").unwrap_or(slug);
    if !valid_id(slug) {
        return Err("invalid Codex model");
    }
    Ok(slug)
}
pub struct ThreadPlan {
    identity: Identity,
    generation: u64,
    expected: Option<String>,
    request: Value,
}
impl ThreadPlan {
    /// Supply history only after the operator has approved a new thread and reviewed the seed.
    pub fn prepare(
        identity: Identity,
        generation: u64,
        resume: Option<&Thread>,
        model: Option<&str>,
        history: &[Value],
    ) -> RequestResult<Self> {
        if generation == 0
            || identity.session_id.trim().is_empty()
            || identity.profile.trim().is_empty()
            || identity.cwd.trim().is_empty()
            || identity.cwd.contains('\0')
        {
            return Err("invalid session scope");
        }
        let mut params = json!({"cwd":identity.cwd,"personality":"none"});
        let mut instructions = identity.developer_instructions.clone();
        let method = if let Some(saved) = resume {
            if restoration(&identity, Some(saved), false, generation) != Decision::Resume
                || !history.is_empty()
            {
                return Err("incompatible saved thread");
            }
            params["threadId"] = json!(saved.thread_id);
            "thread/resume"
        } else {
            let seed = render_history_seed(history);
            if !seed.is_empty() {
                if !instructions.is_empty() {
                    instructions.push_str("\n\n")
                }
                instructions.push_str(&seed)
            }
            "thread/start"
        };
        if !instructions.is_empty() {
            params["developerInstructions"] = json!(instructions)
        }
        if let Some(name) = model {
            params["model"] = json!(wire_model(name)?)
        }
        Ok(Self {
            identity,
            generation,
            expected: resume.map(|t| t.thread_id.clone()),
            request: json!({"method":method,"params":params}),
        })
    }
    pub fn request(&self) -> &Value {
        &self.request
    }
    pub fn accept(self, current_generation: u64, result: &Value) -> RequestResult<Thread> {
        if current_generation != self.generation || !result["error"].is_null() {
            return Err("stale or failed thread response");
        }
        let id = [
            &result["thread"]["id"],
            &result["thread"]["sessionId"],
            &result["sessionId"],
            &result["threadId"],
        ]
        .into_iter()
        .filter_map(Value::as_str)
        .find(|s| !s.is_empty())
        .ok_or("missing thread id")?;
        if !valid_id(id) || self.expected.as_deref().is_some_and(|s| s != id) {
            return Err("thread resume mismatch");
        }
        Ok(Thread {
            identity: self.identity,
            generation: self.generation,
            thread_id: id.into(),
        })
    }
}
pub struct TurnRequest<'a> {
    pub text: &'a str,
    pub model: Option<&'a str>,
    pub effort: Option<&'a str>,
    pub service_tier: Option<&'a str>,
}
impl Thread {
    pub fn turn_start(
        &self,
        identity: &Identity,
        generation: u64,
        turn: TurnRequest<'_>,
    ) -> RequestResult<Value> {
        if generation == 0 || restoration(identity, Some(self), true, generation) != Decision::Reuse
        {
            return Err("wrong thread or generation");
        }
        let mut params = json!({"threadId":self.thread_id,"input":cli_text_input(turn.text)?});
        if let Some(name) = turn.model {
            params["model"] = json!(wire_model(name)?)
        }
        if let Some(effort) = turn.effort {
            if !matches!(
                effort,
                "none" | "minimal" | "low" | "medium" | "high" | "xhigh" | "max" | "persistent"
            ) {
                return Err("unsupported reasoning effort");
            }
            params["effort"] = json!(effort)
        }
        if let Some(tier) = turn.service_tier {
            params["serviceTier"] = match tier {
                "priority" | "fast" => json!("fast"),
                "default" => Value::Null,
                _ => return Err("unsupported CLI service tier"),
            };
        }
        Ok(json!({"method":"turn/start","params":params}))
    }
    pub fn event_matches(&self, generation: u64, turn_id: &str, params: &Value) -> bool {
        generation > 0
            && self.generation == generation
            && valid_id(turn_id)
            && params["threadId"] == self.thread_id.as_str()
            && params.get("turnId").unwrap_or(&params["turn"]["id"]) == turn_id
    }
}

crate::hermes_cli::config::readers! {
    AgentCfg {
        stream_drain_timeout,
    }
    ReasoningConfig {
        enabled,
        effort,
    }
}

pub fn matches_codex_progress_delta_types(value: &str) -> bool {
    matches!(
        value,
        "response.output_text.delta"
            | "response.reasoning_summary_text.delta"
            | "response.text.delta"
            | "response.audio.delta"
            | "response.function_call_arguments.delta"
            | "response.reasoning_text.delta"
            | "response.refusal.delta"
    )
}

pub fn matches_mcp_like_item_types(value: &str) -> bool {
    matches!(value, "mcpToolCall" | "dynamicToolCall")
}

pub fn lookup_stable_id_prefixes(key: &str) -> Option<&'static str> {
    match key {
        "commandExecution" => Some("exec"),
        "fileChange" => Some("apply_patch"),
        _ => None,
    }
}

pub fn matches_codex_tool_item_types(value: &str) -> bool {
    matches!(
        value,
        "commandExecution" | "fileChange" | "mcpToolCall" | "dynamicToolCall" | "webSearch"
    )
}

pub fn lookup_static_tool_names(key: &str) -> Option<&'static str> {
    match key {
        "commandExecution" => Some("exec_command"),
        "fileChange" => Some("apply_patch"),
        "webSearch" => Some("web_search"),
        _ => None,
    }
}

pub fn lookup_preview_fields(key: &str) -> Option<&'static str> {
    match key {
        "commandExecution" => Some("command"),
        "webSearch" => Some("query"),
        _ => None,
    }
}

crate::native::inputs::fields! {
    ApiKwargs {
        input,
    }
    Args {
        command,
    }
    Message {
        content,
        display_kind,
        role,
    }
    Params {
        delta,
        item,
        text,
    }
    Usage {
        cache_write_input_tokens ["cacheWriteInputTokens"],
        cached_input_tokens ["cachedInputTokens"],
        output_tokens ["outputTokens"],
        reasoning_output_tokens ["reasoningOutputTokens"],
        total_tokens ["totalTokens"],
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Item {
        aggregated_output ["aggregatedOutput"] || "",
        arguments || {},
        changes || [],
        command || "",
        content_items ["contentItems"] || [],
        cwd || "",
        duration_ms ["durationMs"],
        error,
        exit_code ["exitCode"],
        id || "",
        name,
        output,
        query || "",
        result,
        server || "mcp",
        status || "unknown",
        success => true,
        text || "",
    }
}

pub const DEFAULT_STREAM_DRAIN_TIMEOUT: f64 = 2.0;

crate::native::inputs::required! {
    AnnouncedAlias {
        output_index,
        sequence,
    }
    Args {
        command,
    }
    Last {
        after_tool,
        text,
        tool_seen,
    }
    Pending {
        arguments,
        item,
        output_index,
        sequence,
    }
    Reply {
        final_response,
    }
    Sanitized {
        extra_body,
    }
    Update {
        followup,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    AppServerEfforts {
        persistent ["persistent"],
        ultra ["ultra"],
    }
    EventType {
        delta ["delta"],
        function_call ["function_call"],
    }
    ExtraBody {
        prompt_cache_retention ["prompt_cache_retention"],
    }
    Sanitized {
        prompt_cache_retention ["prompt_cache_retention"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Params {
        delta_or_text ["delta", "text"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    AgentCfg {
        stream_drain_timeout,
    }
    First {
        content,
        role,
    }
    Note {
        method || "",
        params,
    }
    Pending {
        output_index,
    }
    ReasoningConfig {
        enabled,
    }
    Sanitized {
        extra_body,
    }
}

crate::native::inputs::edits! {
    Sanitized {
        pop_extra_body remove ["extra_body"],
        pop_prompt_cache_retention remove ["prompt_cache_retention"] => null,
    }
}

crate::native::inputs::assign! {
    FinalRow {
        set_content ["content"],
    }
    Message {
        set_content ["content"],
        set_display_kind ["display_kind"] => "hidden",
    }
    Pending {
        set_arguments ["arguments"],
    }
    Sanitized {
        set_extra_body ["extra_body"],
    }
    StreamKwargs {
        set_stream ["stream"] => true,
    }
}

crate::native::inputs::checks! {
    First {
        role_is_user ["role"] eq => "user",
    }
    Item {
        name_is_skill_view ["name"] eq => "skill_view",
        type_is_function_call ["type"] eq => "function_call",
    }
    Message {
        role_is_not_assistant ["role"] ne => "assistant",
    }
    ReasoningConfig {
        enabled_is_false ["enabled"] eq => false,
    }
}

crate::native::inputs::normalized! {
    ReasoningConfig {
        effort_strip_lower ["effort"] trim_lower true true => "",
    }
}
