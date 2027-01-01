//! User-facing refusal details. The host supplies redacted error text and
//! classifier verdicts. No diagnostic calls a model or retries a request.
use crate::storage_user_copy::{disk_full_notice, out_of_space};
use serde_json::Value;
use std::path::Path;

const SITE_FAILURE_CODES: &[&str] = &[
    "context_overflow",
    "truncated",
    "invalid_response",
    "empty_response",
    "loop_error",
    "interpreter_shutdown",
    "session_busy",
    "gateway_connection",
    "host_error",
    "malformed_tool_call",
];

fn short(text: &str, limit: Option<usize>) -> String {
    let first = text.trim().split(['\n', '\r']).next().unwrap_or_default();
    if let Some(limit) = limit {
        if first.chars().count() > limit {
            let prefix: String = first.chars().take(limit.saturating_sub(1)).collect();
            return format!("{}…", prefix.trim_end());
        }
    }
    first.into()
}

pub fn refusal_text(error: &str, data: &Value) -> String {
    let mut field = data["field"]
        .as_str()
        .unwrap_or_default()
        .trim()
        .to_string();
    let detail = data["detail"].as_str().unwrap_or_default().trim();
    if error == "launch_credentials_unavailable" {
        let named = if field.is_empty() {
            String::new()
        } else {
            let reason = if detail.is_empty() {
                "unavailable"
            } else {
                detail
            };
            format!(" ({field}: {reason})")
        };
        return format!(
            "Session credentials changed or are unavailable{named}. Start a new chat with /new.\n\nDetails: {error}{named}"
        );
    }
    if field.is_empty() {
        field = data["fields"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join(", ");
    }
    if detail.is_empty() && field.is_empty() {
        return error.into();
    }
    if field.is_empty() {
        field = "unnamed field".into();
    }
    if detail.is_empty() {
        format!("{error} ({field})")
    } else {
        format!("{error} ({field}: {detail})")
    }
}

pub fn chat_error_response(
    error: &str,
    data: &Value,
    provider: &str,
    model: &str,
    failure_reason: Option<&str>,
    classify: impl FnOnce(&str, &str, &str) -> String,
) -> String {
    let stamped = failure_reason.unwrap_or_default().trim();
    if SITE_FAILURE_CODES.contains(&stamped) && !error.trim().is_empty() {
        return error.trim().into();
    }
    let classified;
    let reason = if stamped.is_empty() {
        classified = classify(error, provider, model);
        classified.as_str()
    } else {
        stamped
    };
    let provider = if provider.is_empty() {
        "The provider"
    } else {
        provider
    };
    let model = if model.is_empty() {
        "the current model"
    } else {
        model
    };
    let lead = match reason {
        "auth" | "auth_permanent" => {
            format!("{provider} rejected authentication. Check your provider settings.")
        }
        "model_not_found" => format!("{provider} cannot find {model}. Choose a model with /model."),
        "rate_limit" | "upstream_rate_limit" => {
            format!("{provider} is rate limiting requests. Wait before using /retry.")
        }
        "upstream_blocked" => format!("{provider} blocked the request. Check the provider policy."),
        "overloaded" => format!("{provider} is overloaded. Try /retry later."),
        "server_error" => format!("{provider} returned a server error. Try /retry later."),
        "timeout" => format!("{provider} timed out. Check the connection and try /retry."),
        _ => "The request failed. Check the details before using /retry.".into(),
    };
    let details = short(&refusal_text(error, data), Some(300));
    format!("{lead}\nDetails: {details}")
}

pub fn agent_init_failure_message(
    home: &Path,
    error: &str,
    data: &Value,
    code: Option<i32>,
    gateway_unavailable: bool,
    error_type: &str,
) -> String {
    if out_of_space(home, code, error, data) {
        return disk_full_notice("Your message was not sent.", home);
    }
    let text = short(
        &refusal_text(error, data),
        (!gateway_unavailable).then_some(120),
    );
    let reason = if text.is_empty() { error_type } else { &text };
    format!("The agent could not start. Your message was not sent. {reason}")
}

pub fn lookup_reason_keys(key: &str) -> Option<&'static str> {
    match key {
        "auth" | "auth_permanent" => Some("auth"),
        "billing" => Some("billing"),
        "model_not_found" => Some("model_not_found"),
        "rate_limit" | "upstream_rate_limit" => Some("rate_limit"),
        "upstream_blocked" => Some("upstream_blocked"),
        "overloaded" => Some("overloaded"),
        "server_error" => Some("server_error"),
        "timeout" => Some("timeout"),
        _ => None,
    }
}

pub const SUMMARY_LIMIT: usize = 120;

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn stamped_failures_take_precedence_and_details_are_bounded() {
        let render = |reason, text: &str| {
            chat_error_response(text, &Value::Null, "", "", Some(reason), |_, _, _| panic!())
        };
        assert_eq!(render("session_busy", " Busy "), "Busy");
        let long = "字".repeat(301);
        let text = render("auth_permanent", &long);
        assert!(text.contains("authentication"));
        assert_eq!(text.split("Details: ").nth(1).unwrap().chars().count(), 300);
        assert_eq!(short("one\ntwo", None), "one");
    }

    #[test]
    fn rpc_details_and_changed_key_guidance() {
        let data = json!({"fields":["a","b"],"detail":"unavailable"});
        assert_eq!(
            refusal_text("invalid", &data),
            "invalid (a, b: unavailable)"
        );
        assert!(refusal_text("launch_credentials_unavailable", &Value::Null).contains("/new"));
        assert_eq!(
            refusal_text("invalid", &json!({"detail":"bad"})),
            "invalid (unnamed field: bad)"
        );
    }
}
