//! Authenticated helpers for /api/jobs/{job_id}. No scheduler or worker starts.
use crate::cron::jobs::CronStore;
use serde_json::{json, Value};
pub type ApiResult = Result<Value, (u16, &'static str)>;
pub const UPDATE_ALLOWED_FIELDS: &[&str] = &[
    "name", "schedule", "prompt", "deliver", "skills", "skill", "repeat", "enabled", "timezone",
];
pub fn guard(job_id: &str, authorized: bool) -> Result<(), (u16, &'static str)> {
    if !authorized {
        return Err((401, "invalid_api_key"));
    }
    if job_id.len() != 12
        || !job_id
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
    {
        return Err((400, "invalid_job_id"));
    }
    Ok(())
}
pub fn job_response(job: Result<Option<Value>, String>, notify: impl FnOnce()) -> ApiResult {
    let job = job
        .map_err(|_| (500, "cron_store_error"))?
        .filter(Value::is_object)
        .ok_or((404, "job_not_found"))?;
    notify();
    Ok(json!({"job":job}))
}
pub fn handle_get_job(store: &CronStore, id: &str, authorized: bool) -> ApiResult {
    guard(id, authorized)?;
    job_response(store.get_job(id), || {})
}
pub fn sanitize_update(body: &Value, scan: impl FnOnce(&str) -> bool) -> ApiResult {
    let mut fields = body.as_object().ok_or((400, "invalid_body"))?.clone();
    fields.retain(|k, _| UPDATE_ALLOWED_FIELDS.contains(&k.as_str()));
    if fields.is_empty() {
        return Err((400, "no_valid_fields"));
    }
    for key in ["name", "prompt", "schedule"] {
        if fields.get(key).is_some_and(|v| !v.is_string()) {
            return Err((400, "invalid_field_type"));
        }
    }
    if fields
        .get("name")
        .and_then(Value::as_str)
        .is_some_and(|s| s.chars().count() > 200)
    {
        return Err((400, "name_too_long"));
    }
    if let Some(prompt) = fields.get("prompt").and_then(Value::as_str) {
        if prompt.chars().count() > 5000 {
            return Err((400, "prompt_too_long"));
        }
        if !prompt.is_empty() && !scan(prompt) {
            return Err((400, "unsafe_cron_prompt"));
        }
    }
    if fields.get("enabled").is_some_and(|v| !v.is_boolean()) {
        return Err((400, "invalid_enabled"));
    }
    Ok(Value::Object(fields))
}
pub fn handle_update_job(
    store: &CronStore,
    id: &str,
    body: &Value,
    authorized: bool,
    scan: impl FnOnce(&str) -> bool,
    notify: impl FnOnce(),
) -> ApiResult {
    guard(id, authorized)?;
    let fields = sanitize_update(body, scan)?;
    let updated = store.update_job(id, &fields);
    if let Err(e) = &updated {
        if [
            "Invalid ",
            "Expected ",
            "Cron job field",
            "Unknown timezone",
            "Cannot update",
        ]
        .iter()
        .any(|prefix| e.starts_with(*prefix))
        {
            return Err((400, "invalid_cron_update"));
        }
    }
    job_response(updated, notify)
}

crate::native::inputs::required! {
    Sanitized {
        name,
        prompt,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Sanitized {
        name ["name"],
        prompt ["prompt"],
    }
}
