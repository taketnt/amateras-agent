//! User-facing text for gateway refusals and session failures. Lead phrases that
//! clients match on (`session busy`) are part of the wire contract.

use serde_json::Value;

const DETAIL_LIMIT: usize = 400;
const DEFAULT_COPY: (&str, &str) = ("The request failed", "Send /retry, or switch with /model.");
const AUTH_LOCK_TIMEOUT_PREFIX: &str = "Timed out waiting for auth store lock";

pub const AGENT_STILL_STARTING: &str = "Amateras is still starting this session (loading tools), so this command could not run yet. Wait for the status bar to show ready and try again.";
/// Recorded cause when a deferred build finished without attaching an agent.
pub const AGENT_BUILD_ABANDONED: &str =
    "agent build aborted: the session was closed or replaced before the build finished";
pub const AGENT_MISSING_FOR_TURN: &str = "Amateras could not start the assistant for this session, so your message was not run. Reopen the session (or start a new one with /new) and send it again.";

/// Copy for a provider failure code.
fn code_copy(code: &str) -> Option<(&'static str, &'static str)> {
    const KEY: (&str, &str) = (
        "The model provider rejected the API key",
        "Fix the key with /model, then /retry.",
    );
    const CREDIT: (&str, &str) = (
        "The model provider reports no credit left",
        "Top up the account or switch with /model.",
    );
    const RATE: (&str, &str) = (
        "The model provider is rate-limiting requests",
        "Wait a moment, then /retry.",
    );
    Some(match code {
        "auth" | "auth_permanent" => KEY,
        "billing" | "billing_unverified" => CREDIT,
        "rate_limit" | "upstream_rate_limit" => RATE,
        "upstream_blocked" => ("A firewall/CDN in front of the model provider blocked the request", "Set a User-Agent via the provider's extra_headers, or switch with /model."),
        "region_blocked" => ("The model provider does not serve requests from your region", "Switch provider or model with /model."),
        "overloaded" => ("The model provider is overloaded", "Wait a moment, then /retry."),
        "server_error" => ("The model provider had an internal error", "Wait a moment, then /retry."),
        "timeout" => ("The model provider did not answer in time", "Try /retry; if it keeps happening, switch with /model."),
        "context_overflow" => ("The conversation is too long for this model", "Run /compress, then /retry."),
        "payload_too_large" => ("The request was too large for this model", "Run /compress, then /retry."),
        "model_not_found" => ("The model provider does not know this model", "Pick another model with /model."),
        "content_policy_blocked" => ("The model provider refused this request (content policy)", "Rephrase and send again."),
        "provider_policy_blocked" => ("The model provider refused this request (account policy)", "Switch with /model."),
        "data_policy_denied" => ("This model may train on your data, and this chat holds a connected-app result", "Switch to a no-training model with /model, or start a new chat with /new."),
        "guardrail_blocked" => ("The model provider's prompt-injection guardrail blocked the request (not your key)", "Change the guardrail to Redact or Flag in the provider's settings, or switch with /model."),
        "format_error" => ("The model provider rejected the request format", "Try /retry; if it persists, switch with /model."),
        "local_runtime_unavailable" => ("The local model server is not running", "Try /retry once it is up, or switch with /model."),
        "ssl_cert_verification" => ("The connection to the model provider could not be verified (TLS)", "Check the endpoint's certificate, then /retry."),
        _ => return None,
    })
}

/// Fallback copy for the failing layer.
fn layer_copy(layer: &str) -> Option<(&'static str, &'static str)> {
    Some(match layer {
        "auth" => (
            "The model provider rejected the credentials",
            "Fix them with /model, then /retry.",
        ),
        "billing" => (
            "The model provider reports no credit left",
            "Top up the account or switch with /model.",
        ),
        "endpoint" => (
            "Your custom model endpoint did not answer",
            "Check the endpoint is running, then /retry.",
        ),
        "streaming" => (
            "The connection to the model provider dropped mid-reply",
            "Send /retry.",
        ),
        "disk" => (
            "The disk is full, so Amateras could not save the turn",
            "Free some space, then /retry.",
        ),
        "gateway" => (
            "Amateras hit an internal error while running this turn",
            "Send /retry; type /logs for the trace.",
        ),
        "provider" => (
            "The model provider returned an error",
            "Send /retry, or switch with /model.",
        ),
        _ => return None,
    })
}

/// Text of an `error_surface` member; empty for missing or falsy values.
fn member(surface: &Value, key: &str) -> String {
    match surface.get(key) {
        Some(Value::String(s)) => s.clone(),
        None | Some(Value::Null | Value::Bool(false)) => String::new(),
        Some(other) => other.to_string(),
    }
}

fn copy_for(surface: &Value) -> (&'static str, &'static str) {
    code_copy(&member(surface, "code"))
        .or_else(|| layer_copy(&member(surface, "layer")))
        .unwrap_or(DEFAULT_COPY)
}

pub fn turn_error_title(surface: &Value) -> String {
    let title = copy_for(surface).0;
    let provider = member(surface, "provider");
    match provider.trim() {
        "" => title.to_owned(),
        provider => format!("{title} ({provider})"),
    }
}

pub fn turn_error_hint(surface: &Value, recoverable: bool) -> String {
    let retryable = surface.get("retryable") != Some(&Value::Bool(false));
    if member(surface, "code") == "local_runtime_unavailable" && !(recoverable && retryable) {
        return "Start the local model server, or switch with /model.".into();
    }
    let hint = copy_for(surface).1;
    if recoverable {
        hint.to_owned()
    } else {
        hint.replace("Send /retry", "Pick another model with /model")
    }
}

/// Assistant-slot text for a turn that produced no reply.
pub fn turn_error_text(error: &str, surface: &Value, recoverable: bool) -> String {
    let mut detail = error.split_whitespace().collect::<Vec<_>>().join(" ");
    if detail.chars().count() > DETAIL_LIMIT {
        detail = detail.chars().take(DETAIL_LIMIT - 1).collect::<String>() + "…";
    }
    let mut lines = vec![format!(
        "{}. Your message was not answered.",
        turn_error_title(surface)
    )];
    if !detail.is_empty() {
        lines.push(format!("Details: {detail}"));
    }
    lines.push(turn_error_hint(surface, recoverable));
    lines.join("\n")
}

/// Refusal for a history-changing command while the session is busy.
pub fn busy_message(command: &str, compressing: bool) -> String {
    let command = command.trim_start_matches('/');
    if compressing {
        format!("session busy — a /compress is running; run /{command} when it finishes.")
    } else {
        format!("session busy — Amateras is still replying. Stop the current reply first (Stop button, or Ctrl+C in a terminal), then run /{command}.")
    }
}

/// `cli_login_refusal` marks an external CLI's own refusal, which already names its fix.
pub fn agent_init_failed_message(error: &str, cli_login_refusal: bool) -> String {
    if cli_login_refusal {
        return error.to_owned();
    }
    let detail = error.trim_end_matches(['.', ' ']);
    let advice = if detail.contains(AUTH_LOCK_TIMEOUT_PREFIX) {
        "Wait for the other process to release the lock (or exit it — check for a running background Amateras process), then retry."
    } else {
        "Check the model and provider with /model."
    };
    format!("Amateras could not start the assistant for this session. Details: {detail}. {advice}")
}

pub fn resume_failed_message(error: &str, store_contention: bool) -> String {
    if store_contention {
        format!("Could not reopen that session because its storage is busy. Details: {error}. Wait a moment, then retry reopening the same session.")
    } else {
        format!("Could not reopen that session (its transcript could not be read). Details: {error}. Start a new session (/new), or pick another from /sessions.")
    }
}
