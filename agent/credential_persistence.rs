//! Borrowed credentials retain a change marker, never a copied token.
use serde_json::Value;
use sha2::{Digest, Sha256};
pub fn borrowed(source: &str, provider: &str) -> bool {
    let source = source.trim().to_ascii_lowercase();
    let provider = provider.trim().to_ascii_lowercase();
    !source.is_empty()
        && source != "manual"
        && !source.starts_with("manual:")
        && !matches!(
            (provider.as_str(), source.as_str()),
            ("anthropic", "hermes_pkce")
                | ("minimax-oauth", "oauth")
                | ("openai-codex" | "xai-oauth", "device_code")
        )
}
pub fn secret_key(name: &str) -> bool {
    let mut key = String::new();
    let mut lower = false;
    for ch in name.trim().chars() {
        if ch.is_ascii_uppercase() && lower {
            key.push('_')
        }
        key.push(if matches!(ch, '-' | '.') {
            '_'
        } else {
            ch.to_ascii_lowercase()
        });
        lower = ch.is_ascii_digit() || ch.is_ascii_lowercase();
    }
    matches!(
        key.as_str(),
        "apikey"
            | "authorization"
            | "credential"
            | "credentials"
            | "password"
            | "secret"
            | "token"
            | "tokens"
            | "key"
    ) || ["_token", "_key", "_password", "_secret", "_credentials"]
        .iter()
        .any(|end| key.ends_with(end))
}
pub fn fingerprint(value: &str) -> Option<String> {
    if value.is_empty() {
        return None;
    }
    let digest = format!("{:x}", Sha256::digest(value.as_bytes()));
    Some(format!("sha256:{}", &digest[..16]))
}
pub fn strip_secrets(value: &mut Value) {
    match value {
        Value::Object(map) => {
            map.retain(|k, _| !secret_key(k));
            map.values_mut().for_each(strip_secrets)
        }
        Value::Array(a) => a.iter_mut().for_each(strip_secrets),
        _ => {}
    }
}
pub fn sanitize_borrowed(payload: &Value, provider: &str) -> Value {
    if !borrowed(payload["source"].as_str().unwrap_or_default(), provider) {
        return payload.clone();
    }
    let marker = [
        "agent_key",
        "access_token",
        "refresh_token",
        "api_key",
        "token",
        "secret",
    ]
    .iter()
    .filter_map(|k| payload[*k].as_str())
    .chain(
        payload
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(k, _)| secret_key(k))
            .filter_map(|(_, v)| v.as_str()),
    )
    .find_map(fingerprint);
    let mut out = payload.clone();
    strip_secrets(&mut out);
    if let Some(s) = marker {
        out["secret_fingerprint"] = Value::String(s)
    }
    out
}
