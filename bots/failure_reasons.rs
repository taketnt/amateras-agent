pub const RUNTIME_OFFLINE: &str = "runtime_offline";
pub const QUEUED_EXPIRED: &str = "queued_expired";
pub const DELIVERY_TIMEOUT: &str = "delivery_timeout";
pub const AGENT_BLOCKED: &str = "agent_blocked";
pub const CANCELLED: &str = "cancelled";
pub const PROVIDER_AUTH_OR_ACCESS: &str = "provider_auth_or_access";
pub const PROVIDER_QUOTA_LIMIT: &str = "provider_quota_limit";
pub const PROVIDER_RATE_LIMIT: &str = "provider_rate_limit";
pub const PROVIDER_SERVER_ERROR: &str = "provider_server_error";
pub const CONTEXT_OVERFLOW: &str = "context_overflow";
pub const MISSING_CONFIG: &str = "missing_config";
pub const MODEL_UNAVAILABLE: &str = "model_unavailable";
pub const TARGET_SCOPE_UNRESOLVED: &str = "target_scope_unresolved";
pub const UNKNOWN: &str = "unknown";
pub const HELD_NOT_SENT: &str = "runtime_coordination_required";
pub const COORDINATION_UNAVAILABLE: &str = "coordination_unavailable";
pub const RETRY_RESUME: &str = "resume";
pub const RETRY_COMPRESS_THEN_RESUME: &str = "compress_then_resume";
pub const RETRY_NONE: &str = "none";
pub const ALL_REASONS: &[&str] = &[
    RUNTIME_OFFLINE,
    QUEUED_EXPIRED,
    DELIVERY_TIMEOUT,
    AGENT_BLOCKED,
    CANCELLED,
    PROVIDER_AUTH_OR_ACCESS,
    PROVIDER_QUOTA_LIMIT,
    PROVIDER_RATE_LIMIT,
    PROVIDER_SERVER_ERROR,
    CONTEXT_OVERFLOW,
    MISSING_CONFIG,
    MODEL_UNAVAILABLE,
    TARGET_SCOPE_UNRESOLVED,
    UNKNOWN,
];
pub const OWNER_STATE_REFUSALS: &[&str] = &[
    "queue_full",
    "runtime_draining",
    "runtime_retired",
    "stale_epoch",
    "stale_generation",
    "storage_unavailable",
    HELD_NOT_SENT,
    "session_busy",
    "not_found",
];
pub const AUTO_RETRYABLE: &[&str] = &[
    RUNTIME_OFFLINE,
    DELIVERY_TIMEOUT,
    PROVIDER_RATE_LIMIT,
    PROVIDER_SERVER_ERROR,
];

use serde_json::Value;
pub fn retry_action(reason: &str) -> &'static str {
    if AUTO_RETRYABLE.contains(&reason) {
        RETRY_RESUME
    } else if reason == CONTEXT_OVERFLOW {
        RETRY_COMPRESS_THEN_RESUME
    } else {
        RETRY_NONE
    }
}
pub fn turn_failure_text(stdout: &str, stderr: &str) -> String {
    [stdout.trim(), stderr.trim()]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}
pub fn result_retry_action(v: &Value) -> &'static str {
    if !crate::native::json_truthy(&v["failed"]) {
        return RETRY_NONE;
    }
    retry_action(classify_agent_error(&turn_failure_text(
        v["error"].as_str().unwrap_or(""),
        v["failure_reason"].as_str().unwrap_or(""),
    )))
}
pub fn classify_agent_error(text: &str) -> &'static str {
    let s = text.to_ascii_lowercase();
    let has = |items: &[&str]| items.iter().any(|t| s.contains(*t));
    let mut codes = Vec::new();
    for marker in ["error code", "status", "http"] {
        for (_, tail) in s.match_indices(marker).map(|(i, m)| (i, &s[i + m.len()..])) {
            let tail = if marker == "status" {
                tail.trim_start().strip_prefix("code").unwrap_or(tail)
            } else {
                tail
            };
            let tail = if marker == "http" {
                tail
            } else {
                tail.strip_prefix(':').unwrap_or(tail)
            }
            .trim_start();
            if tail
                .get(3..)
                .and_then(|t| t.chars().next())
                .is_some_and(|c| c.is_alphanumeric() || c == '_')
            {
                continue;
            }
            if let Some(code) = tail.get(..3).and_then(|c| c.parse::<u16>().ok()) {
                codes.push(code);
            }
        }
    }
    if s.match_indices("could not read this profile's ")
        .any(|(i, prefix)| {
            s[i + prefix.len()..]
                .split_once('(')
                .is_some_and(|(field, reason)| {
                    !field.is_empty() && reason.starts_with("an internal profile-scoping bug")
                })
        })
        || s.contains("served_profile_child_env(inherit_credentials=true)")
    {
        TARGET_SCOPE_UNRESOLVED
    } else if has(&["authentication_error", "invalid api key"])
        || codes.contains(&401)
        || codes.contains(&403)
    {
        PROVIDER_AUTH_OR_ACCESS
    } else if codes.contains(&402) || has(&["out of funds", "quota", "balance"]) {
        PROVIDER_QUOTA_LIMIT
    } else if codes.contains(&429)
        || s.match_indices("rate").any(|(i, _)| {
            let rest = &s[i + 4..];
            let mut chars = rest.chars();
            rest.starts_with("limit")
                || (chars.next().is_some_and(|c| c != '\n') && chars.as_str().starts_with("limit"))
        })
    {
        PROVIDER_RATE_LIMIT
    } else if codes.iter().any(|c| (500..600).contains(c))
        || has(&["servererror", "server error", "server_error", "overloaded"])
    {
        PROVIDER_SERVER_ERROR
    } else if has(&["context length", "context_overflow", "maximum context"]) {
        CONTEXT_OVERFLOW
    } else if has(&[
        "no llm provider configured",
        "missing config",
        "no access token",
    ]) {
        MISSING_CONFIG
    } else if s.contains("model_not_found")
        || s.split('\n').any(|line| {
            line.split_once("model ").is_some_and(|(_, rest)| {
                rest.contains("not found") || rest.contains("does not exist")
            })
        })
    {
        MODEL_UNAVAILABLE
    } else {
        UNKNOWN
    }
}
pub fn delivery_failure_reason<'a>(reason: &'a str, text: &str) -> &'a str {
    let r = reason.trim();
    if r == "target_busy" || ALL_REASONS.contains(&r) {
        r
    } else {
        classify_agent_error(text)
    }
}

#[test]
fn classify_boundaries_priority_and_retry() {
    use serde_json::json;
    for (s, expected) in [
        ("rate.limit", PROVIDER_RATE_LIMIT),
        ("rate\nlimit", UNKNOWN),
        ("HTTP: 503", UNKNOWN),
        ("status code: 503", PROVIDER_SERVER_ERROR),
        ("HTTP 429é", UNKNOWN),
        ("model x\nnot found", UNKNOWN),
        ("status: 401 quota", PROVIDER_AUTH_OR_ACCESS),
        ("status 429 quota", PROVIDER_QUOTA_LIMIT),
        ("model test not found", MODEL_UNAVAILABLE),
        ("no access token", MISSING_CONFIG),
    ] {
        assert_eq!(classify_agent_error(s), expected, "{s}");
    }
    assert_eq!(
        result_retry_action(&json!({"failed":1,"error":"maximum context"})),
        RETRY_COMPRESS_THEN_RESUME
    );
    assert_eq!(
        result_retry_action(&json!({"failed":true,"failure_reason":"overloaded"})),
        RETRY_RESUME
    );
    assert_eq!(
        delivery_failure_reason(" target_busy ", "quota"),
        "target_busy"
    );
    assert_eq!(
        delivery_failure_reason("bad", "quota"),
        PROVIDER_QUOTA_LIMIT
    );
    assert_eq!(turn_failure_text(" a ", " b "), "a\nb");
    assert_eq!(retry_action(QUEUED_EXPIRED), RETRY_NONE);
}
