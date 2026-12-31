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

pub fn matches_secret_value_keys(value: &str) -> bool {
    matches!(
        value,
        "access_token"
            | "refresh_token"
            | "agent_key"
            | "api_key"
            | "apikey"
            | "api_token"
            | "auth_token"
            | "authorization"
            | "bearer_token"
            | "client_secret"
            | "credential"
            | "credentials"
            | "id_token"
            | "oauth_token"
            | "private_key"
            | "secret_key"
            | "session_token"
            | "password"
            | "secret"
            | "token"
            | "tokens"
    )
}

pub fn suffix_secret_value_suffixes(value: &str) -> bool {
    [
        "_api_key",
        "_api_token",
        "_access_token",
        "_auth_token",
        "_refresh_token",
        "_bearer_token",
        "_client_secret",
        "_id_token",
        "_oauth_token",
        "_private_key",
        "_session_token",
        "_secret_key",
        "_password",
        "_secret",
        "_token",
        "_key",
    ]
    .iter()
    .any(|part| value.ends_with(part))
}

pub fn matches_safe_secretish_metadata_keys(value: &str) -> bool {
    matches!(
        value,
        "secret_fingerprint"
            | "secret_source"
            | "token_type"
            | "scope"
            | "client_id"
            | "agent_key_id"
            | "agent_key_expires_at"
            | "agent_key_expires_in"
            | "agent_key_reused"
            | "agent_key_obtained_at"
            | "expires_at"
            | "expires_at_ms"
            | "expires_in"
            | "last_refresh"
            | "last_status"
            | "last_status_at"
            | "last_error_code"
            | "last_error_reason"
            | "last_error_message"
            | "last_error_reset_at"
    )
}
