//! Authentication metadata only. Credentials never enter this module.
use serde_json::{json, Value};
pub fn auth_preference(section: &Value) -> &'static str {
    match section["auth"]
        .as_str()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase()
        .replace('-', "_")
        .as_str()
    {
        "api_key" => "api_key",
        "subscription" => "subscription",
        "auto" | "" => "auto",
        _ => "disabled",
    }
}
pub fn ordered(preference: &str, subscription: bool, key: bool) -> Vec<&'static str> {
    let mut out = Vec::new();
    if subscription && matches!(preference, "auto" | "subscription") {
        out.push("subscription");
    }
    if key && matches!(preference, "auto" | "api_key") {
        out.push("api_key");
    }
    out
}
pub fn access_status(section: &Value, subscription: bool, key: bool) -> Value {
    let pref = auth_preference(section);
    let choices = ordered(pref, subscription, key);
    let reason = choices
        .is_empty()
        .then_some("No matching host authorization");
    json!({"available":!choices.is_empty(),"reason":reason,"source":choices.first(),"auth":pref,
        "credentials":{"subscription":subscription,"api_key":key}})
}
fn vendor_reason(body: &str) -> String {
    if let Ok(v) = serde_json::from_str::<Value>(body) {
        for node in [&v["detail"], &v["error"], &v] {
            if let Some(s) = node
                .as_str()
                .or_else(|| node["message"].as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                return s.into();
            }
        }
    }
    body.trim().into()
}
pub fn rejects_key(status: u16, body: &str, classified_auth: bool) -> bool {
    let s = vendor_reason(body).to_ascii_lowercase();
    let key = ["apikey", "api key", "api-key", "api_key"]
        .iter()
        .any(|p| s.contains(*p));
    status == 401
        || status == 400 && key
        || status == 403
            && classified_auth
            && (key || s.contains("permission") || s.contains("scope"))
}
