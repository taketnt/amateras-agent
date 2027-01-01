//! Structured errors for the gateway and client. Only caller-approved text is displayed.
use super::error_classifier::classify_api_error;
use serde_json::{json, Value};

pub const NON_RETRYABLE_REASONS: &[&str] = &[
    "auth",
    "auth_permanent",
    "billing",
    "billing_unverified",
    "content_policy_blocked",
    "provider_policy_blocked",
    "data_policy_denied",
    "model_not_found",
    "format_error",
    "ssl_cert_verification",
    "context_overflow",
    "interpreter_shutdown",
    "upstream_blocked",
    "region_blocked",
    "guardrail_blocked",
    "reasoning_configuration",
    "malformed_tool_call",
    "claude_code_refresh_blocked",
];

fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or_default()
}
fn disk_full(m: &str) -> bool {
    let lower = m.to_lowercase();
    [
        "no space left on device",
        "disk is full",
        "database or disk is full",
        "disk full",
        "enospc",
        "sqlite_full",
    ]
    .iter()
    .any(|p| lower.contains(*p))
}
fn stream_drop(m: &str) -> bool {
    let lower = m.to_lowercase();
    [
        "stream connection",
        "peer closed connection",
        "incomplete chunked read",
        "connection broken",
        "stream ended prematurely",
        "sse",
        "mid-stream",
    ]
    .iter()
    .any(|p| lower.contains(*p))
}
fn custom(provider: &str) -> bool {
    let p = provider.trim().to_lowercase();
    p.starts_with("custom:")
        || matches!(
            p.as_str(),
            "custom" | "local" | "llama.cpp" | "llamacpp" | "ollama" | "lmstudio" | "vllm"
        )
}
pub fn auth_kind(provider: &str, oauth: bool) -> &'static str {
    if oauth
        || matches!(
            provider.trim().to_ascii_lowercase().as_str(),
            "openai-codex" | "xai-oauth" | "claude-subscription-directsdk"
        )
    {
        "oauth"
    } else {
        "api_key"
    }
}
fn surface(layer: &str, code: &str, retryable: bool, provider: &str, model: &str) -> Value {
    let provider = if code == "claude_code_refresh_blocked" {
        "anthropic"
    } else {
        provider
    };
    let mut v = json!({"layer":layer,"code":code,"retryable":retryable});
    if !provider.is_empty() {
        v["provider"] = json!(provider);
        v["provider_label"] = json!(provider);
    }
    if !model.is_empty() {
        v["model"] = json!(model);
    }
    if code == "claude_code_refresh_blocked" {
        v["retryable"] = json!(false);
        v["auth_kind"] = json!("oauth");
        v["message"] = json!("Renew your Claude Code session in Claude Code.");
    } else if layer == "auth" && !provider.is_empty() {
        v["auth_kind"] = json!(auth_kind(provider, false));
        let key = match provider {
            "openai" => Some("OPENAI_API_KEY"),
            "anthropic" => Some("ANTHROPIC_API_KEY"),
            "openrouter" => Some("OPENROUTER_API_KEY"),
            "google" | "gemini" => Some("GEMINI_API_KEY"),
            _ => None,
        };
        if let Some(key) = key {
            v["api_key_env"] = json!(key);
        }
    }
    v
}

fn layer(reason: &str, message: &str, provider: &str) -> &'static str {
    match reason {
        "auth" | "auth_permanent" | "claude_code_refresh_blocked" => "auth",
        "billing" | "billing_unverified" => "billing",
        "loop_error"
        | "interpreter_shutdown"
        | "session_busy"
        | "gateway_connection"
        | "host_error"
        | "workspace_unavailable"
        | "launch_credentials_unavailable" => "gateway",
        "local_runtime_unavailable" => "endpoint",
        "truncated"
        | "empty_response"
        | "invalid_response"
        | "context_overflow"
        | "malformed_tool_call" => "provider",
        "timeout" | "ssl_cert_verification" if custom(provider) => "endpoint",
        _ if stream_drop(message) => "streaming",
        _ => "provider",
    }
}

fn effects(mut v: Value, r: &Value) -> Value {
    if r["tools_may_have_run"] == true {
        v["tools_may_have_run"] = json!(true);
        v["retryable"] = json!(false);
        if let Some(o) = v.as_object_mut() {
            o.remove("resets_at");
        }
    }
    v
}

pub fn build_error_surface_from_result(r: &Value, provider: &str, model: &str) -> Option<Value> {
    let message = text(r, "error");
    let reason = text(r, "failure_reason").trim();
    if !r.is_object() || message.is_empty() && reason.is_empty() {
        return None;
    }
    let primary = text(&r["primary_auth_failure"], "provider");
    let mut v = if disk_full(message) {
        surface("disk", "disk_full", false, provider, model)
    } else if r["billing_block"] == true || matches!(reason, "billing" | "billing_unverified") {
        surface(
            "billing",
            if reason.is_empty() { "billing" } else { reason },
            false,
            provider,
            model,
        )
    } else if matches!(reason, "auth" | "auth_permanent") && !primary.is_empty() {
        surface("auth", "auth", false, primary, "")
    } else if reason.is_empty() {
        if stream_drop(message) {
            surface("streaming", "stream_drop", true, provider, model)
        } else {
            surface("provider", "unknown", true, provider, model)
        }
    } else {
        let retry = r["failure_retryable"]
            .as_bool()
            .unwrap_or_else(|| !NON_RETRYABLE_REASONS.contains(&reason));
        let mut v = surface(
            layer(reason, message, provider),
            reason,
            retry,
            provider,
            model,
        );
        if reason == "data_policy_denied" && model.ends_with(":free") {
            v["free_model"] = json!(true);
        }
        if matches!(reason, "invalid_provider" | "persistent_rejected") && !message.is_empty() {
            v["message"] = json!(message);
        }
        if let Some(at) = r["failure_resets_at"].as_f64() {
            v["resets_at"] = json!(at);
        }
        v
    };
    if v["auth_kind"] == "api_key" && r["auth_kind"] == "oauth" {
        v["auth_kind"] = json!("oauth");
        if let Some(o) = v.as_object_mut() {
            o.remove("api_key_env");
        }
    }
    Some(effects(v, r))
}

fn auth_surface(a: &Value, message: &str, provider: &str, model: &str, now: f64) -> Value {
    let code = text(a, "code").trim();
    if code == "claude_code_refresh_blocked" {
        return surface("auth", code, false, "anthropic", model);
    }
    if code == "invalid_provider" {
        let mut v = surface("provider", code, false, "", model);
        v["message"] = json!(message);
        return v;
    }
    let p = match text(a, "provider").trim() {
        "" | "auto" => provider,
        other => other,
    }
    .to_lowercase();
    let p = if code == "no_provider_configured" || p == "auto" {
        ""
    } else {
        p.as_str()
    };
    if a["status_code"] == 429
        || a["rate_limited"] == true
        || matches!(code, "rate_limit" | "rate_limited")
    {
        let mut v = surface("provider", "rate_limit", true, p, model);
        if let Some(delay) = a["retry_after"].as_f64().filter(|d| *d > 0.0) {
            v["resets_at"] = json!(now + delay);
        }
        return v;
    }
    if code == "temporarily_unavailable" || a["retryable"] == true && a["relogin_required"] != true
    {
        let c = match code {
            "" | "temporarily_unavailable" | "upstream_blocked" => "overloaded",
            c => c,
        };
        return surface("provider", c, true, p, model);
    }
    surface("auth", "auth_permanent", false, p, model)
}

/// Accept a structured exception chain. Keep side-effect evidence authoritative over retry hints.
pub fn build_error_surface_from_exception(
    e: &Value,
    provider: &str,
    model: &str,
    now: f64,
) -> Option<Value> {
    let message = text(e, "message");
    if disk_full(message) || e["errno"] == 28 {
        return Some(effects(
            surface("disk", "disk_full", false, provider, model),
            e,
        ));
    }
    let mut current = Some(e);
    while let Some(v) = current {
        if v["type"] == "AuthError" {
            return Some(effects(auth_surface(v, message, provider, model, now), e));
        }
        current = v
            .get("cause")
            .filter(|v| !v.is_null())
            .or_else(|| v.get("context"));
    }
    let module = text(e, "module").split('.').next().unwrap_or_default();
    if !matches!(
        module,
        "openai"
            | "httpx"
            | "httpcore"
            | "anthropic"
            | "botocore"
            | "boto3"
            | "google"
            | "grpc"
            | "requests"
            | "aiohttp"
            | "ssl"
            | "socket"
            | "urllib"
    ) && e.get("status_code").is_none()
        && e["response"].get("status_code").is_none()
    {
        let name = if text(e, "type").is_empty() {
            "Error"
        } else {
            text(e, "type")
        };
        return Some(effects(surface("gateway", name, true, provider, model), e));
    }
    let error = classify_api_error(e, provider, model, now);
    let synthetic = json!({"error":error.message,"failure_reason":error.reason.as_str(),
        "failure_retryable":error.retryable,"auth_kind":e["auth_kind"],"tools_may_have_run":e["tools_may_have_run"],
        "failure_resets_at":error.error_context["reset_at"]});
    build_error_surface_from_result(&synthetic, provider, model)
}

pub fn matches_free_tier_retryable_kinds(value: &str) -> bool {
    matches!(value, "rate_limited" | "at_capacity" | "outage")
}

crate::native::inputs::fields! {
    @module result_inputs;
    Result {
        error || "",
        failure_reason || "",
        failure_resets_at,
        failure_retryable,
        free_plan_limit,
        free_tier,
        tools_may_have_run,
        usage_limit,
        usage_window_message || "",
    }
}

crate::native::inputs::required! {
    FreeTier {
        kind,
    }
    Primary {
        provider,
    }
    Surface {
        code,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    FreeTier {
        kind,
        message || "",
    }
    Plan {
        org_id,
    }
    Primary {
        provider,
    }
}

crate::native::inputs::edits! {
    Surface {
        pop_resets_at remove ["resets_at"] => null,
    }
}

crate::native::inputs::assign! {
    Surface {
        set_free_model ["free_model"] => true,
        set_message ["message"],
        set_provider_label ["provider_label"],
        set_resets_at ["resets_at"],
        set_retryable ["retryable"],
        set_tools_may_have_run ["tools_may_have_run"] => true,
        set_usage_limit ["usage_limit"],
    }
    Synthetic {
        set_failure_resets_at ["failure_resets_at"],
    }
}

crate::native::inputs::checks! {
    Primary {
        has_provider ["provider"] truthy,
    }
    Result {
        tools_may_have_run_is_true ["tools_may_have_run"] eq => true,
    }
}

crate::native::inputs::normalized! {
    Result {
        failure_reason_strip ["failure_reason"] trim true true => "",
    }
}
