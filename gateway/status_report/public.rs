use serde_json::{json, Map, Value};
pub(super) fn valid(s: &str, extra: &str) -> bool {
    s.len() <= 64
        && s.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || extra.contains(c))
}
pub(super) fn code(s: &str) -> bool {
    valid(s, "_") && s.as_bytes()[0].is_ascii_lowercase() && s == s.to_ascii_lowercase()
}
pub(super) fn platform(s: &str) -> bool {
    valid(s, "_-") && s == s.to_ascii_lowercase()
}
pub fn is_profile_platform_status_key(s: &str) -> bool {
    s.split_once(':')
        .is_some_and(|(p, k)| platform(p) && platform(k))
}
pub fn strip_private_platform_entry_keys(mut v: Value) -> Value {
    if let Some(m) = v.as_object_mut() {
        m.remove("writer_pid");
        m.remove("writer_start_time");
    }
    v
}
pub fn merge_profile_gateway_platforms(
    out: &mut Map<String, Value>,
    profiles: &Value,
    active: &str,
) {
    for (p, items) in profiles.as_object().into_iter().flatten() {
        if p == active {
            continue;
        }
        for (k, v) in items.as_object().into_iter().flatten() {
            let key = format!("{p}:{k}");
            if v.is_object() && is_profile_platform_status_key(&key) {
                out.entry(key)
                    .or_insert_with(|| strip_private_platform_entry_keys(v.clone()));
            }
        }
    }
}
pub fn project_gateway_platforms(
    items: &Value,
    configured: Option<&[String]>,
    running: bool,
    state: &str,
) -> Value {
    Value::Object(
        items
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(k, v)| {
                let allowed = if k.contains(':') {
                    is_profile_platform_status_key(k)
                } else {
                    configured.is_none_or(|list| list.contains(k))
                };
                allowed && (running || (state == "startup_failed" && v["state"] == "fatal"))
            })
            .map(|(k, v)| (k.clone(), strip_private_platform_entry_keys(v.clone())))
            .collect(),
    )
}
pub fn public_platform_entry(v: &Value) -> Value {
    let mut r = json!({});
    if !v["state"].is_null() {
        r["state"] = match v["state"].as_str() {
            Some(
                "connected" | "connecting" | "disabled" | "disconnected" | "fatal" | "paused"
                | "retrying" | "running" | "ok",
            ) => v["state"].clone(),
            _ => json!("unknown"),
        };
    }
    if v["error_code"].as_str().is_some_and(code) {
        r["error_code"] = v["error_code"].clone()
    }
    if v["needs_attention"].is_boolean() {
        r["needs_attention"] = v["needs_attention"].clone()
    }
    for key in ["retrying_since", "updated_at"] {
        if let Some(s) = v[key].as_str() {
            if let Some(t) = crate::cron::jobs_time::parse_aware(s) {
                r[key] = json!(crate::cron::jobs_time::utc_iso(t));
            }
        }
    }
    r
}
pub fn public_exit_reason(reason: &Value) -> Option<&str> {
    reason.as_str().filter(|s| code(s))
}
