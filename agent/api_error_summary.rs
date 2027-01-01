//! Summarize provider failures without retaining unredacted response excerpts.
use serde_json::Value;
pub const PROVIDER_STREAM_PARSE_MARKERS: &[&str] = &[
    "expected ident at line",
    "expected value at line",
    "eof while parsing a value at line",
    "eof while parsing a string at line",
    "eof while parsing a list at line",
    "eof while parsing an object at line",
    "key must be a string at line",
    "trailing characters at line",
    "trailing comma at line",
    "expected `,` or `}` at line",
    "expected `,` or `]` at line",
    "expected `:` at line",
    "invalid escape at line",
    "invalid number at line",
    "found while parsing a string at line",
];
const NETWORK: &[&str] = &[
    "temporary failure in name resolution",
    "name or service not known",
    "nodename nor servname provided, or not known",
    "getaddrinfo failed",
    "no address associated with hostname",
    "network is unreachable",
];

pub fn is_provider_stream_parse_error(class: &str, message: &str) -> bool {
    let lower = message.to_lowercase();
    crate::native::failure::is_a(class, "ValueError")
        && PROVIDER_STREAM_PARSE_MARKERS
            .iter()
            .any(|p| lower.contains(*p))
}

fn tag(text: &str, tag: &str) -> Option<String> {
    let lower = text.to_ascii_lowercase();
    let from = lower.find(&format!("<{tag}"))?;
    let start = lower[from..].find('>')? + from + 1;
    let end = lower[start..].find(&format!("</{tag}>"))? + start;
    let body = &text[start..end];
    (!body.contains('<')).then(|| body.split_whitespace().collect::<Vec<_>>().join(" "))
}

pub fn html_page_title(text: &str) -> Option<String> {
    let lower = text.to_ascii_lowercase();
    (lower.contains("<!doctype") || lower.contains("<html"))
        .then(|| tag(text, "title").unwrap_or_default())
}

fn entitlement(lower: &str) -> bool {
    lower.contains("do not have an active grok subscription")
        || lower.contains("grok")
            && (lower.contains("out of available resources")
                || lower.contains("does not have permission"))
}

pub fn is_entitlement_failure(context: &Value, status: Option<u16>) -> bool {
    if !matches!(status, Some(401 | 403) | None) || !context.is_object() {
        return false;
    }
    let lower = ["message", "reason", "code", "error"]
        .iter()
        .map(|k| context[*k].to_string())
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    !lower.contains("[wke=unauthenticated:")
        && !lower.contains("oauth2 access token could not be validated")
        && entitlement(&lower)
}

pub fn coerce_api_error_detail(v: &Value) -> String {
    const KEYS: [&str; 5] = ["message", "detail", "error", "code", "type"];
    match v {
        Value::Null => String::new(),
        Value::String(t) => t.clone(),
        Value::Array(a) => a
            .iter()
            .map(coerce_api_error_detail)
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("; "),
        Value::Object(o) => {
            for k in KEYS {
                if let Some(t) = o
                    .get(k)
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
                {
                    return t.into();
                }
            }
            for k in KEYS {
                if let Some(t) = o
                    .get(k)
                    .map(coerce_api_error_detail)
                    .filter(|s| !s.is_empty())
                {
                    return t;
                }
            }
            v.to_string()
        }
        _ => v.to_string(),
    }
}

pub fn summarize_api_error(
    error: &Value,
    timeout_summary: Option<&str>,
    redact: impl Fn(&str) -> String,
) -> String {
    let raw = error
        .as_str()
        .or_else(|| error["message"].as_str())
        .unwrap_or_default();
    let mut node = Some(error);
    while let Some(v) = node {
        let lower = v
            .as_str()
            .or_else(|| v["message"].as_str())
            .unwrap_or("")
            .to_lowercase();
        if NETWORK.iter().any(|m| lower.contains(*m)) {
            return "Amateras can't reach the model provider. Check your internet connection and try again.".into();
        }
        node = v
            .get("cause")
            .filter(|v| !v.is_null())
            .or_else(|| v.get("context"));
    }
    if let Some(t) = timeout_summary {
        return redact(t);
    }
    let head = |s: &str, n: usize| redact(s).chars().take(n).collect::<String>();
    if is_provider_stream_parse_error(error["type"].as_str().unwrap_or(""), raw) {
        return format!("Malformed provider streaming response: {}", head(raw, 300));
    }
    let status = error["status_code"].as_u64().map(|n| format!("HTTP {n}"));
    if let Some(title) = html_page_title(raw) {
        let mut parts: Vec<_> = status.into_iter().collect();
        parts.push(if title.is_empty() {
            "HTML error page (title not found)".into()
        } else {
            title
        });
        if let Some(ray) = raw
            .split_once("Cloudflare Ray ID:")
            .and_then(|(_, v)| tag(v, "strong"))
        {
            parts.push(format!("Ray {ray}"));
        }
        return redact(&parts.join(" — "));
    }
    if error["type"] == "GeminiAPIError" {
        return head(raw, 1000);
    }
    let prefix = status.map(|v| format!("{v}: ")).unwrap_or_default();
    let body = &error["body"];
    let snippet = error["response"]["text"].as_str().unwrap_or("").trim();
    let payload = serde_json::from_str::<Value>(snippet).unwrap_or_default();
    let mut detail = [
        &body["error"]["message"],
        &body["message"],
        &payload["error"]["message"],
        &payload["message"],
    ]
    .into_iter()
    .map(coerce_api_error_detail)
    .find(|v| !v.is_empty())
    .map(|v| head(&v, 300))
    .unwrap_or_else(|| {
        if snippet.is_empty() {
            head(raw, 500)
        } else {
            head(snippet, 300)
        }
    });
    if entitlement(&detail.to_lowercase()) && !detail.contains("X Premium+ does NOT include") {
        detail.push_str(" — xAI rejected the account. Check model access, subscription and quota, or switch providers with /model.");
    }
    format!("{prefix}{detail}")
}

pub fn mask_api_key_for_logs(key: &str, callback: bool) -> Option<String> {
    if callback {
        return Some("<entra-id-bearer>".into());
    }
    let n = key.chars().count();
    match n {
        0 => None,
        1..=12 => Some("***".into()),
        _ => Some(format!(
            "{}...{}",
            key.chars().take(8).collect::<String>(),
            key.chars().skip(n - 4).collect::<String>()
        )),
    }
}

pub fn clean_error_message(message: &str) -> String {
    if message.is_empty() {
        return "Unknown error".into();
    }
    if html_page_title(message).is_some() {
        return "Service temporarily unavailable (HTML error page returned)".into();
    }
    let clean = super::redact::diagnostic(message)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if clean.chars().count() > 150 {
        format!("{}...", clean.chars().take(150).collect::<String>())
    } else {
        clean
    }
}

crate::native::inputs::fields! {
    Body {
        message,
    }
    Payload {
        error,
        message,
    }
}

crate::native::inputs::required! {
    Err {
        message,
    }
    Payload {
        message,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Lower {
        grok ["grok"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Err {
        message,
    }
}

crate::native::inputs::checks! {
    Payload {
        has_message ["message"] truthy,
    }
}
