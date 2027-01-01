//! Provider-reported credit limits for a single completion. No client or key management.

/// An account with a partial output allowance can finish a smaller answer.
/// Reject fractions and malformed separators instead of guessing a token cap.
pub fn affordable_max_tokens_from_error(message: &str) -> Option<u64> {
    let count = AFFORDABLE_TOKENS_PATTERN.captures(message)?.get(1)?;
    let digits = count.as_str().trim_end_matches(',');
    let suffix = &message[count.end()..];
    if suffix.starts_with(char::is_alphabetic)
        || suffix
            .strip_prefix('.')
            .is_some_and(|s| s.starts_with(|c: char| c.is_ascii_digit()))
    {
        return None;
    }
    let mut groups = digits.split(',');
    let first = groups.next()?;
    if first.is_empty()
        || (digits.contains(',') && first.len() > 3)
        || groups.any(|part| part.len() != 3)
    {
        return None;
    }
    let cap = digits
        .replace(',', "")
        .parse::<u64>()
        .ok()?
        .checked_sub(64)?;
    (cap >= 512).then_some(cap)
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[
        Input::new("AMATERAS_OPENROUTER_CACHE", InputType::Text, None),
        Input::new("AMATERAS_OPENROUTER_CACHE_TTL", InputType::Text, None),
        Input::new("OPENAI_BASE_URL", InputType::Text, None),
    ]
};

/// Only the Codex route applies a raised trigger for capped context windows.
pub fn compression_threshold_for_model(
    model: &str,
    provider: &str,
    autoraise: bool,
) -> Option<f64> {
    let slug = model.trim().rsplit('/').next()?.to_ascii_lowercase();
    if slug == "trinity-large-thinking" {
        return Some(0.75);
    }
    if !provider.trim().eq_ignore_ascii_case("openai-codex") || slug.ends_with("-900k") {
        return None;
    }
    if slug == "gpt-5.3-codex-spark" {
        return Some(0.70);
    }
    let capped = if slug.contains("astra") {
        !slug.contains("900k")
    } else {
        slug == "gpt-daybreak-blue-latest"
            || [
                "gpt-5.4",
                "gpt-5.5",
                "gpt-5.6",
                "gpt-6-sol",
                "gpt-6.1-sol",
                "gpt-6-luna",
            ]
            .iter()
            .any(|family| {
                slug.strip_prefix(family)
                    .is_some_and(|suffix| suffix.is_empty() || suffix.starts_with(['-', '.']))
            })
    };
    (autoraise && capped).then_some(0.85)
}

crate::hermes_cli::config::readers! {
    LocalCfg {
        model_default_headers ["model", "default_headers"],
        model_extra_headers ["model", "extra_headers"],
    }
    OrConfig {
        response_cache => false,
        response_cache_ttl => 300,
    }
    ReasoningCfg {
        enabled,
        effort,
    }
    Cfg {
        auxiliary_free_only ["auxiliary", "free_only"] => false,
        auxiliary_openrouter_model ["auxiliary", "openrouter_model"],
    }
    ModelCfg {
        default,
        provider,
        base_url,
    }
    LoadConfig {
        auxiliary_transient_retries ["auxiliary", "transient_retries"],
    }
    TaskConfig {
        provider => "",
        model => "",
        base_url => "",
        api_key => "",
        key_env,
        api_key_env,
        api_mode,
        extra_body,
        reasoning_effort,
    }
    Config {
        provider,
        model,
        reasoning_effort,
    }
    ReasoningConfig {
        enabled,
    }
}

crate::native::records::snapshot! {
    pub struct FallbackDestination {
        provider: String,
        base_url: String,
        api_mode: Option<String>,
        model: Option<String>,
    }
}

crate::native::records::snapshot! {
    pub struct CompressionFastLane {
        certified_non_reasoning: bool,
        reasoning_config: Option<std::collections::BTreeMap<String, serde_json::Value>>,
    }
}

crate::native::records::snapshot! {
    pub struct ProfileProjection {
        body: std::collections::BTreeMap<String, serde_json::Value>,
        reasoning_extra: std::collections::BTreeMap<String, serde_json::Value>,
        top_level: std::collections::BTreeMap<String, serde_json::Value>,
        handles_reasoning: bool,
        messages_wire: bool => false,
    }
}

crate::native::records::snapshot! {
    pub struct ResolvedAuxRoute {
        client: serde_json::Value,
        final_model: Option<String>,
        resolved_provider: String,
        effective_provider: String,
    }
}

crate::native::records::record! {
    pub struct PreparedAuxRequest {
        client: serde_json::Value,
        final_model: Option<String>,
        kwargs: std::collections::BTreeMap<String, serde_json::Value>,
        resolved_provider: String,
        request_provider: String,
        resolved_model: Option<String>,
        resolved_base_url: Option<String>,
        resolved_api_key: Option<String>,
        resolved_api_mode: Option<String>,
        effective_timeout: f64,
        effective_extra_body: std::collections::BTreeMap<String, serde_json::Value>,
        base_info: String,
    }
}

crate::native::records::snapshot! {
    pub struct LadderStep {
        kind: String,
        args: Vec<serde_json::Value>,
    }
}

crate::native::records::record! {
    pub struct LadderRoute {
        client: serde_json::Value,
        task: Option<String>,
        tag: String,
        async_mode: bool,
        base_info: String,
        resolved_provider: String,
        resolved_model: Option<String>,
        resolved_base_url: Option<String>,
        resolved_api_key: Option<String>,
        resolved_api_mode: Option<String>,
        final_model: Option<String>,
        main_runtime: Option<std::collections::BTreeMap<String, serde_json::Value>>,
        route_info: Option<std::collections::BTreeMap<String, String>>,
        timeout: Option<f64>,
    }
}

pub fn lookup_local_server_aliases(key: &str) -> Option<&'static str> {
    match key {
        "ollama" | "vllm" | "llamacpp" | "llama.cpp" | "llama-cpp" => Some("custom"),
        _ => None,
    }
}

pub const ORDERED_MAIN_RUNTIME_FIELDS: &[&str] = &[
    "provider",
    "model",
    "base_url",
    "api_key",
    "api_mode",
    "auth_mode",
];

pub const ORDERED_FAST_MODEL_EXCLUDE: &[&str] = &[
    "thinking",
    "reason",
    "-r1",
    "minilm",
    ":batch",
    ":free",
    "o1-",
    "o3-",
    "o4-",
    "codex",
    "audio",
    "-vl",
    "embed",
    "-tts",
    "-transcribe",
    "-realtime",
    "-image",
    "-search-preview",
];

pub fn matches_timeout_no_retry_tasks(value: &str) -> bool {
    matches!(value, "compression" | "vision" | "title_generation")
}

pub fn lookup_provider_vision_models(key: &str) -> Option<&'static str> {
    match key {
        "xiaomi" => Some("mimo-v2.5"),
        "zai" => Some("glm-5.3-flash"),
        _ => None,
    }
}

pub const ORDERED_REASONING_DETAIL_TEXT_FIELDS: &[&str] =
    &["summary", "thinking", "content", "text"];

pub fn matches_nvidia_provider_names(value: &str) -> bool {
    matches!(
        value,
        "nvidia" | "nvidia-nim" | "nim" | "build-nvidia" | "nemotron"
    )
}

/// Select only from the host's already filtered catalog. Preserve catalog order inside each family.
pub fn fast_catalog_model<'a>(ids: &'a [&str]) -> Option<&'a str> {
    let candidates: Vec<_> = ids
        .iter()
        .map(|&id| (id, id.to_ascii_lowercase()))
        .filter(|(_, lower)| {
            !ORDERED_FAST_MODEL_EXCLUDE
                .iter()
                .any(|pattern| lower.contains(pattern))
        })
        .collect();
    ORDERED_FAST_MODEL_FAMILIES.iter().find_map(|family| {
        candidates
            .iter()
            .find(|(_, lower)| lower.contains(family))
            .map(|(id, _)| *id)
    })
}

pub const ORDERED_FAST_MODEL_FAMILIES: &[&str] = &[
    "gpt-mini-latest",
    "gpt-nano-latest",
    "claude-haiku-latest",
    "gemini-flash-latest",
    "gpt-5.4-nano",
    "gpt-5.4-mini",
    "gpt-5-mini",
    "haiku-4.5",
    "gemini-3.6-flash",
    "flash-lite",
    "-nano",
    "-mini",
    "-flash",
    "haiku",
];

pub fn matches_providers_without_vision(value: &str) -> bool {
    matches!(value, "kimi-coding-cn")
}

pub fn matches_anthropic_compat_providers(value: &str) -> bool {
    matches!(value, "minimax" | "minimax-oauth" | "minimax-cn")
}

pub fn lookup_api_key_provider_aux_models_fallback(key: &str) -> Option<&'static str> {
    match key {
        "gemini" => Some("gemini-3.6-flash"),
        "zai" => Some("glm-4.5-flash"),
        "kimi-coding" | "kimi-coding-cn" => Some("kimi-k2-turbo-preview"),
        "stepfun" => Some("step-3.5-flash"),
        "gmi" => Some("google/gemini-3.1-flash-lite-preview"),
        "anthropic" => Some("claude-haiku-4-5-20251001"),
        "ai-gateway" => Some("google/gemini-3-flash"),
        "opencode-zen" => Some("gemini-3-flash"),
        "opencode-go" => Some("glm-5"),
        "kilocode" => Some("google/gemini-3.6-flash"),
        "ollama-cloud" => Some("nemotron-3-nano:30b"),
        "tencent-tokenhub" | "tencent-tokenplan" => Some("hy4-preview"),
        _ => None,
    }
}

pub fn matches_fast_model_tasks(value: &str) -> bool {
    matches!(value, "title_generation")
}

crate::native::patterns::compiled!(
    AFFORDABLE_TOKENS_PATTERN,
    r#"(?i)can only afford\s+([0-9][0-9,]*)"#
);

crate::native::inputs::fields! {
    AnthropicKwargs {
        extra_body || {},
        output_config,
    }
    Kwargs {
        extra_body,
        max_completion_tokens,
        max_tokens,
        messages => [],
        no_progress_timeout,
        reasoning_config ["_reasoning_config"],
        response_format,
        stop,
        stream,
        task,
        temperature,
        timeout,
        tool_choice,
        tools,
        top_p,
    }
    MergedExtra {
        reasoning,
    }
    Metadata {
        auxiliary_task || "",
    }
    ModelExtra {
        reasoning_details,
    }
    Msg {
        role => "user",
        tool_calls,
    }
    RejectedKwargs {
        model,
    }
    RespKwargs {
        model,
        tools,
    }
    Response {
        choices || [],
    }
    RetryKwargs {
        extra_body,
        model,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Block {
        type_field ["type"],
    }
    Data {
        active_provider,
        choices,
        error,
        id => "",
        model => "",
        object => "chat.completion",
        providers => {},
        usage,
    }
    Entry {
        api_mode,
        timeout,
        transport || "",
    }
    Tool {
        function || {},
    }
}

pub const AUX_STREAM_NO_PROGRESS_TIMEOUT_SECONDS: f64 = 60.0;
pub const CODEX_GPT54_GPT55_COMPACTION_THRESHOLD: f64 = 0.85;
pub const CODEX_SPARK_COMPACTION_THRESHOLD: f64 = 0.70;
pub const AUX_UNHEALTHY_TTL_SECONDS: usize = 600;
pub const DEFAULT_TRANSIENT_RETRIES: usize = 2;
pub const TRANSIENT_RETRY_BACKOFF_BASE: f64 = 1.0;
pub const CLIENT_CACHE_MAX_SIZE: usize = 64;
pub const DEFAULT_AUX_TIMEOUT: f64 = 30.0;
pub const COMPRESSION_TIMEOUT_FLOOR_SECONDS: f64 = 300.0;
pub const AUX_STREAM_CEILING_FLOOR_SECONDS: f64 = 600.0;
pub const AUX_STREAM_CEILING_MULTIPLIER: f64 = 4.0;
pub const AFFORDABLE_RETRY_FLOOR_TOKENS: usize = 512;
pub const AFFORDABLE_RETRY_MARGIN_TOKENS: usize = 64;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Config {
        model || "",
        provider || "",
    }
    Context {
        api_mode || "chat_completions",
        attempt,
        local_model,
        model || "unknown",
        provider || "auxiliary",
        request_id || "",
        response_model,
        route_class,
    }
    CustomEntry {
        api_mode || "",
        base_url || "",
        model,
        name,
    }
    Detail {
        content,
        summary,
        text,
    }
    FallbackEntry {
        model,
        provider,
    }
    MainRuntime {
        base_url || "",
        model,
        provider,
        requested_provider,
    }
    ModelCfg {
        base_url || "",
        provider || "",
    }
    Outcome {
        exception,
        result,
    }
    Provider {
        scope,
    }
    ReasoningCfg {
        effort || "medium",
    }
    RelayContext {
        provider,
        task,
    }
    TaskConfig {
        api_mode || "",
    }
}

crate::native::inputs::required! {
    Acc {
        arguments,
        id,
        name,
    }
    Context {
        model,
        provider,
        route_class,
    }
    Data {
        choices,
    }
    ExtraBody {
        provider,
    }
    JsonSchema {
        schema,
    }
    Kwargs {
        messages,
        timeout,
    }
    MergedExtra {
        reasoning,
    }
    Msg {
        tool_calls,
    }
    RespKwargs {
        instructions,
    }
    RetryKwargs {
        main_runtime,
        max_tokens,
    }
    Runtime {
        base_url,
    }
    Tc {
        function,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Bare {
        astra ["astra"],
    }
    BaseInfo {
        openrouter ["openrouter"],
    }
    Body {
        reasoning ["reasoning"],
    }
    ErrLower {
        json_schema ["json_schema"],
        output_config ["output_config"],
        response_format ["response_format"],
        unavailable ["unavailable"],
    }
    ErrStr {
        max_tokens ["max_tokens"],
        unsupported_parameter ["unsupported_parameter"],
    }
    JsonSchema {
        schema ["schema"],
    }
    Kwargs {
        temperature ["temperature"],
    }
    MergedExtra {
        response_format ["response_format"],
        session_id ["session_id"],
        tags ["tags"],
    }
    RespKwargs {
        prompt_cache_key ["prompt_cache_key"],
        prompt_cache_retention ["prompt_cache_retention"],
    }
    Response {
        choices ["choices"],
    }
    Result {
        reasoning ["reasoning"],
    }
    Supported {
        none ["none"],
    }
    TaskReasoning {
        enabled ["enabled"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Detail {
        summary_or_content_or_text ["summary", "content", "text"],
    }
    Entry {
        api_mode_or_transport ["api_mode", "transport"],
    }
    Kwargs {
        max_tokens_or_max_completion_tokens ["max_tokens", "max_completion_tokens"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Agg {
        model || "",
        provider || "",
    }
    CallerExtraBody {
        response_format,
    }
    Ch {
        finish_reason || "stop",
        message,
    }
    Config {
        reasoning_effort,
    }
    Creds {
        args || [],
        command => "",
    }
    CustomEntry {
        key_cmd => "",
        key_env,
    }
    Err {
        message,
    }
    Extensions {
        network_stream,
    }
    ExtraBody {
        provider,
        reasoning,
        service_tier,
    }
    Kw {
        refused,
    }
    Metadata {
        api_mode || "",
    }
    OrConfig {
        response_cache => false,
        response_cache_ttl => 300,
    }
    ParsedEffort {
        enabled,
    }
    Preset {
        aggregator || {},
    }
    Provider {
        agent_key,
    }
    ReasoningCfg {
        enabled,
    }
    ReasoningConfig {
        enabled,
    }
    ResponseFormat {
        json_schema,
        type_field ["type"],
    }
    TaskConfig {
        base_url => "",
        extra_body,
        key_env,
        model => "",
        provider => "",
        reasoning_effort,
    }
    Tc {
        function || {},
    }
    Tls {
        ssl_ca_cert,
        ssl_verify,
    }
    ToolChoice {
        function => {},
        type_field ["type"] => "",
    }
}

crate::native::inputs::edits! {
    AsyncKwargs {
        setdefault_max_retries insert ["max_retries"] => 0,
    }
    Body {
        pop_reasoning remove ["reasoning"] => null,
    }
    Context {
        pop_local_model remove ["local_model"] => null,
        pop_route_class remove ["route_class"] => null,
    }
    ExtraBody {
        pop_reasoning remove ["reasoning"],
    }
    Kwargs {
        pop_skip_zai_max_tokens remove ["_skip_zai_max_tokens"] => false,
        setdefault_max_retries insert ["max_retries"] => 0,
    }
    RespKwargs {
        pop_issuer_kind remove ["_issuer_kind"] => null,
        pop_wire_aliases remove ["_wire_aliases"] => null,
    }
    RetryKwargs {
        pop_extra_body remove ["extra_body"] => null,
        pop_max_completion_tokens remove ["max_completion_tokens"] => null,
        pop_max_tokens remove ["max_tokens"] => null,
        pop_reasoning_config remove ["_reasoning_config"] => null,
        pop_reasoning_effort remove ["reasoning_effort"] => null,
    }
}

crate::native::inputs::assign! {
    Acc {
        set_id ["id"],
        set_name ["name"],
    }
    AnthropicKwargs {
        set_extra_body ["extra_body"],
        set_output_config ["output_config"],
        set_temperature ["temperature"],
        set_timeout ["timeout"],
    }
    Body {
        set_reasoning ["reasoning"],
    }
    Context {
        set_attempt ["attempt"],
        set_attempt_count ["attempt_count"],
        set_response_model ["response_model"],
    }
    Fields {
        set_extra_body ["extra_body"],
        set_include ["include"],
        set_reasoning ["reasoning"],
        set_service_tier ["service_tier"],
    }
    Kwargs {
        set_extra_body ["extra_body"],
        set_messages ["messages"],
        set_model ["model"],
        set_no_progress_timeout ["no_progress_timeout"],
        set_reasoning_config ["_reasoning_config"],
        set_stream ["stream"] => true,
        set_stream_options ["stream_options"],
        set_temperature ["temperature"],
        set_tools ["tools"],
    }
    LatencyInfo {
        set_queue_wait_ms ["queue_wait_ms"],
        set_summary_generation_ms ["summary_generation_ms"],
    }
    MergedExtra {
        set_reasoning ["reasoning"],
        set_session_id ["session_id"],
        set_tags ["tags"],
    }
    Outcome {
        set_exception ["exception"],
        set_result ["result"],
    }
    OutputConfig {
        set_format ["format"],
    }
    RelayContext {
        set_stream_provider ["stream_provider"],
    }
    RespKwargs {
        set_issuer_kind ["_issuer_kind"],
        set_prompt_cache_key ["prompt_cache_key"],
        set_prompt_cache_retention ["prompt_cache_retention"],
        set_timeout ["timeout"],
        set_tools ["tools"],
        set_wire_aliases ["_wire_aliases"],
    }
    Result {
        set_reasoning ["reasoning"],
    }
    RetryKwargs {
        set_extra_body ["extra_body"],
    }
    RouteInfo {
        set_model ["model"],
        set_provider ["provider"],
    }
    StreamKwargs {
        set_stream ["stream"] => true,
        set_stream_options ["stream_options"],
    }
}

crate::native::inputs::checks! {
    Data {
        has_choices ["choices"] truthy,
    }
    Kw {
        has_refused ["refused"] truthy,
    }
    Kwargs {
        has_stream ["stream"] truthy,
        tool_choice_is_not_null ["tool_choice"] ne => null,
    }
    Live {
        has_base_url ["base_url"] truthy,
    }
    ParsedEffort {
        enabled_is_false ["enabled"] eq => false,
    }
    Provider {
        has_agent_key ["agent_key"] truthy,
    }
    ReasoningCfg {
        enabled_is_not_false ["enabled"] ne => false,
    }
    ReasoningConfig {
        enabled_is_false ["enabled"] eq => false,
    }
    Runtime {
        has_base_url ["base_url"] truthy,
    }
}

crate::native::inputs::normalized! {
    Agg {
        model_strip ["model"] trim true true => "",
        provider_strip ["provider"] trim true true => "",
    }
    Config {
        model_strip ["model"] trim true true => "",
        provider_strip_lower ["provider"] trim_lower true true => "",
    }
    Creds {
        command_strip ["command"] trim true false => "",
    }
    CustomEntry {
        api_mode_strip ["api_mode"] trim false true => "",
        base_url_strip ["base_url"] trim false true => "",
    }
    Entry {
        base_url_strip ["base_url"] trim true true => "",
        transport_strip ["transport"] trim false true => "",
    }
    MainRuntime {
        base_url_strip ["base_url"] trim true true => "",
    }
    ModelCfg {
        base_url_strip ["base_url"] trim false true => "",
        provider_strip_lower ["provider"] trim_lower true true => "",
    }
    Runtime {
        api_mode_strip ["api_mode"] trim true true => "",
    }
    TaskConfig {
        base_url_strip ["base_url"] trim true false => "",
        model_strip ["model"] trim true false => "",
        provider_strip ["provider"] trim true false => "",
    }
    ToolChoice {
        type_field_lower ["type"] lower true false => "",
    }
}

#[cfg(test)]
mod provider_limit_tests {
    use super::*;
    #[test]
    fn preserves_minimum_and_reserve() {
        for (raw, want) in [
            ("576", 512),
            ("577", 513),
            ("1,024", 960),
            ("1024", 960),
            ("1,234,567", 1234503),
        ] {
            for suffix in ["", " tokens.", ", please retry", "."] {
                assert_eq!(
                    affordable_max_tokens_from_error(&format!("You CAN ONLY AFFORD {raw}{suffix}")),
                    Some(want),
                    "{raw}{suffix}"
                );
            }
        }
    }
    #[test]
    fn rejects_non_integral_unusable_or_unrelated_amounts() {
        for raw in [
            "",
            "one",
            "0",
            "64",
            "575",
            "-1024",
            "1,23",
            "1234,567",
            "1,234,56",
            "1024.2",
            "1024e3",
            "1024tokens",
            "18446744073709551616",
        ] {
            assert_eq!(
                affordable_max_tokens_from_error(&format!("can only afford {raw}")),
                None,
                "{raw}"
            );
        }
        for raw in [
            "can afford 1000",
            "can only afford1000",
            "requested 1024",
            "balance is 1500",
        ] {
            assert_eq!(affordable_max_tokens_from_error(raw), None);
        }
    }
}
