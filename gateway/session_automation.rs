//! Look up previously admitted completions on the resolved route owner.
use crate::persistence::authority::admissions::{AdmissionRecord, AdmissionRepository, ResultRow};
use serde_json::{json, Value};
pub fn completion_admission(
    repo: &impl AdmissionRepository,
    owner: &str,
    encoded_identity: &str,
) -> ResultRow<Option<AdmissionRecord>> {
    repo.admitting(owner, encoded_identity)
}
pub fn admission_display(payload: &Value) -> Value {
    let d = payload
        .get("local_automation_v1")
        .filter(|v| v.is_object())
        .unwrap_or(&payload["native_text_v1"]["automation"]);
    let Some(kind) = d["display_kind"]
        .as_str()
        .filter(|s| !s.is_empty() && *s != "plugin_card")
    else {
        return json!({});
    };
    let Some(text) = d["display_text"].as_str().filter(|s| !s.trim().is_empty()) else {
        return json!({});
    };
    let mut card = json!({"display_kind":kind,"display_text":text,"text":payload["text"].as_str().unwrap_or("")});
    if d["notification_category"] == "diagnostic" {
        card["notification_category"] = json!("diagnostic")
    }
    card
}
