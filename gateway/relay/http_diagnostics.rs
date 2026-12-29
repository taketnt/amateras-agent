//! Diagnostic projections for host-supplied HTTP failures. Redaction precedes truncation.
use serde_json::Value;
use std::collections::BTreeMap;
pub const BODY_EXCERPT_CHARS: usize = 200;
pub const BODY_READ_LIMIT: usize = 4096;
pub type Headers = BTreeMap<String, String>;
fn header<'a>(headers: &'a Headers, name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|(k, v)| k.eq_ignore_ascii_case(name) && !v.trim().is_empty())
        .map(|(_, v)| v.as_str())
}
pub fn answered_by_proxy(headers: &Headers) -> bool {
    let server = header(headers, "server").unwrap_or("").to_ascii_lowercase();
    ["Via", "Proxy-Status", "X-Squid-Error"]
        .iter()
        .any(|k| header(headers, k).is_some())
        || [
            "squid",
            "envoy",
            "cloudflare",
            "zscaler",
            "bluecoat",
            "proxysg",
            "netskope",
            "forcepoint",
        ]
        .iter()
        .any(|s| server.contains(*s))
}
pub fn redact_excerpt(
    text: &str,
    limit: usize,
    redact: &impl Fn(&str) -> Option<String>,
) -> String {
    let Some(clean) = redact(text) else {
        return "[redacted]".into();
    };
    let one_line = clean.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = one_line.chars().filter(|c| !c.is_control());
    let mut out: String = chars.by_ref().take(limit).collect();
    if chars.next().is_some() {
        out.push('…');
    }
    out
}
pub fn connector_reason(body: &[u8], redact: &impl Fn(&str) -> Option<String>) -> Option<String> {
    if body.len() > BODY_READ_LIMIT {
        return None;
    }
    let value: Value = serde_json::from_slice(body).ok()?;
    let reason = value["error"].as_str()?.trim();
    (!reason.is_empty()).then(|| redact_excerpt(reason, BODY_EXCERPT_CHARS, redact))
}
pub fn describe_http_error(
    status: u16,
    headers: &Headers,
    body: &[u8],
    redact: impl Fn(&str) -> Option<String>,
) -> String {
    let mut parts = Vec::new();
    for key in ["server", "via", "proxy-status", "x-squid-error"] {
        if let Some(v) = header(headers, key) {
            let clean = if v.len() > BODY_READ_LIMIT {
                "[redacted]".into()
            } else {
                redact_excerpt(v, 120, &redact)
            };
            parts.push(format!("{key}={clean}"));
        }
    }
    if !body.is_empty() {
        let text = if body.len() > BODY_READ_LIMIT {
            "[redacted]".into()
        } else {
            redact_excerpt(&String::from_utf8_lossy(body), BODY_EXCERPT_CHARS, &redact)
        };
        parts.push(format!("body={text:?}"));
    }
    if parts.is_empty() {
        format!("HTTP {status}")
    } else {
        format!("HTTP {status} ({})", parts.join(" "))
    }
}
