//! Local-only health checks through a caller-supplied, proxy-free client.
use super::chat_completion_helpers::estimate_request_context_tokens;
use serde_json::Value;
use std::time::Duration;
/// A non-streaming request cannot be cancelled via the local router.
pub fn streams_llamacpp(
    options: &Value,
    state: Option<&crate::hermes_cli::local_runtime::endpoint::Endpoint>,
) -> bool {
    matches!(
        options["api_mode"].as_str().unwrap_or_default(),
        "" | "chat_completions"
    ) && crate::hermes_cli::local_runtime::capabilities::is_managed_provider(
        options["provider"].as_str().unwrap_or_default(),
        options["base_url"].as_str().unwrap_or_default(),
        state,
    )
}

pub fn stale_giveup() -> i64 {
    std::env::var("AMATERAS_STREAM_STALE_GIVEUP")
        .ok()
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or(5)
}
fn authority(base: &str) -> Option<(&str, &str)> {
    let (scheme, rest) = base.split_once("://")?;
    if !matches!(scheme, "http" | "https") {
        return None;
    }
    let host = rest.split(['/', '?', '#']).next()?;
    if host.is_empty() || host.contains(['@', '\\']) || host.chars().any(char::is_whitespace) {
        return None;
    }
    Some((scheme, host))
}
pub fn health_url(base: &str) -> Option<String> {
    let (scheme, authority) = authority(base)?;
    let authority = authority.to_ascii_lowercase();
    let (host, suffix) = if let Some(rest) = authority.strip_prefix("[::1]") {
        ("[::1]", rest)
    } else {
        authority.split_at(authority.find(':').unwrap_or(authority.len()))
    };
    if !suffix.is_empty() {
        suffix
            .strip_prefix(':')?
            .parse::<u16>()
            .ok()
            .filter(|&n| n > 0)?;
    }
    let host = match host {
        "localhost" => "127.0.0.1",
        "127.0.0.1" | "[::1]" => host,
        _ => return None,
    };
    Some(format!("{scheme}://{host}{suffix}/health"))
}
pub fn retry_recovered_local_server(
    base: &str,
    mode: &str,
    managed: bool,
    streak: &mut i64,
    probe: impl FnOnce(&str, Duration) -> Option<u16>,
) -> bool {
    let limit = stale_giveup();
    if limit <= 0 || *streak < limit || !managed || !matches!(mode, "" | "chat_completions") {
        return false;
    }
    let Some(url) = health_url(base) else {
        return false;
    };
    if probe(&url, Duration::from_secs(3)) != Some(200) {
        return false;
    }
    *streak = limit - 1;
    true
}
pub fn managed_local_load_notice(
    base: &str,
    request: &Value,
    state: &Value,
    loading: &Value,
    prefill: &Value,
) -> Option<String> {
    if !authority(base)?
        .1
        .eq_ignore_ascii_case(authority(state["base_url"].as_str()?)?.1)
    {
        return None;
    }
    let model = request["model"].as_str()?;
    if let Some(percent) = loading[model]["percent"].as_f64() {
        return Some(format!("⏳ loading {model} into memory — {percent}% (responses start once the model is loaded)"));
    }
    let processed = prefill["processed"].as_u64()? as usize;
    let total = estimate_request_context_tokens(request);
    if total > 0 && processed <= total {
        Some(format!(
            "⚙ processing prompt — {}%",
            (processed as f64 / total as f64 * 100.).round_ties_even()
        ))
    } else {
        Some("⚙ processing prompt".into())
    }
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new(
        "AMATERAS_STREAM_STALE_GIVEUP",
        InputType::Integer,
        Some("5"),
    )]
};

crate::native::inputs::fields! {
    ApiKwargs {
        model => "",
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    State {
        base_url => "",
    }
}

crate::native::inputs::required! {
    Prefill {
        processed,
    }
    Progress {
        percent,
    }
}
