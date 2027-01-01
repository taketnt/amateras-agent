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

/// Route the authenticated local listener through the same store as the CLI.
/// This endpoint never launches a scheduler or a delivery worker.
pub(super) fn local_jobs(method: &str, url: &str, body: &Value) -> ApiResult {
    use crate::cron::job_definition::JobStore;
    let (path, query) = url.split_once('?').unwrap_or((url, ""));
    let store_error = (500, "cron_store_error");
    let missing = (404, "job_not_found");
    let open = || {
        let home = crate::amateras_constants::get_amateras_home().map_err(|_| store_error)?;
        CronStore::open(&home).map_err(|_| store_error)
    };
    if path == "/api/jobs" {
        return match method {
            "GET" => {
                let include = query
                    .split('&')
                    .find_map(|p| p.strip_prefix("include_disabled="))
                    .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));
                let jobs = open()?.list_jobs(include, false).map_err(|_| store_error)?;
                Ok(json!({"jobs":jobs.into_iter().map(public_job).collect::<Vec<_>>()}))
            }
            "POST" => {
                let fields = creation_fields(body)?;
                let job = open()?.create_job(&fields).map_err(job_error)?;
                Ok(json!({"job":public_job(job)}))
            }
            _ => Err((405, "method_not_allowed")),
        };
    }
    let suffix = path.strip_prefix("/api/jobs/").ok_or(missing)?;
    let (id, action) = suffix.split_once('/').unwrap_or((suffix, ""));
    guard(id, true)?;
    if suffix.ends_with('/') || !matches!(action, "" | "pause" | "resume" | "run") {
        return Err(missing);
    }
    let store = open()?;
    // Writers also accept display names. Check the exact ID while holding
    // their re-entrant lease to prevent a concurrent rename or deletion
    // from redirecting this operation to a different job.
    let _guard = store.lock_jobs(None).map_err(|_| store_error)?;
    let current = store.get_job(id).map_err(|_| store_error)?.ok_or(missing)?;
    if method == "GET" && action.is_empty() {
        return Ok(json!({"job":public_job(current)}));
    }
    if method == "DELETE" && action.is_empty() {
        return if store.remove_job(id).map_err(|_| store_error)? {
            Ok(json!({"ok":true}))
        } else {
            Err(missing)
        };
    }
    let result = match (method, action) {
        ("PATCH", "") => {
            let fields = sanitize_update(body, |p| {
                crate::cron::prompt_scan::scan_cron_prompt(p).is_ok()
            })?;
            validate_fields(&fields)?;
            if let Some(enabled) = fields["enabled"].as_bool() {
                if fields.as_object().is_none_or(|o| o.len() != 1) {
                    return Err((400, "separate_enabled_update"));
                }
                if enabled {
                    store.resume_job(id)
                } else {
                    store.pause_job(id, None, false)
                }
            } else {
                store.update_job(id, &fields)
            }
        }
        ("POST", "pause") => store.pause_job(id, None, false),
        ("POST", "resume") => store.resume_job(id),
        ("POST", "run") => {
            if !body.is_object() {
                return Err((400, "invalid_body"));
            }
            let text = match body.get("prompt") {
                None | Some(Value::Null) => None,
                Some(value) => {
                    let prompt = value.as_str().ok_or((400, "invalid_field_type"))?;
                    validate_prompt(prompt)?;
                    Some(prompt)
                }
            };
            crate::cron::lifecycle_guard::check_gateway_lifecycle(text, None)
                .map_err(|_| (400, "unsafe_cron_prompt"))?;
            store.trigger_job(id, text)
        }
        _ => return Err((405, "method_not_allowed")),
    };
    Ok(json!({"job":public_job(result.map_err(job_error)?.ok_or(missing)?)}))
}

fn validate_prompt(text: &str) -> Result<(), (u16, &'static str)> {
    if text.chars().count() > 5000 {
        return Err((400, "prompt_too_long"));
    }
    crate::cron::prompt_scan::scan_cron_prompt(text).map_err(|_| (400, "unsafe_cron_prompt"))
}

fn validate_fields(fields: &Value) -> Result<(), (u16, &'static str)> {
    for key in ["name", "schedule"] {
        if fields
            .get(key)
            .is_some_and(|v| v.as_str().is_none_or(|s| s.trim().is_empty()))
        {
            return Err((400, "invalid_field_type"));
        }
    }
    if fields["name"]
        .as_str()
        .is_some_and(|s| s.chars().count() > 200)
    {
        return Err((400, "name_too_long"));
    }
    if !fields["repeat"].is_null() && fields["repeat"].as_i64().is_none_or(|n| n <= 0) {
        return Err((400, "invalid_repeat"));
    }
    if let Some(timezone) = fields.get("timezone") {
        crate::cron::jobs_time::normalize_timezone(timezone)
            .map_err(|_| (400, "invalid_timezone"))?;
    }
    if fields.get("deliver").is_some_and(|v| v != "local") {
        return Err((400, "unsupported_delivery"));
    }
    if !fields["skills"].is_null()
        && fields["skills"]
            .as_array()
            .is_none_or(|items| items.iter().any(|v| !v.is_string()))
    {
        return Err((400, "invalid_skills"));
    }
    if !fields["skill"].is_null() && !fields["skill"].is_string() {
        return Err((400, "invalid_skills"));
    }
    Ok(())
}
fn creation_fields(body: &Value) -> ApiResult {
    let invalid = (400, "invalid_body");
    let mut fields = json!({"deliver":"local"});
    for (k, v) in body.as_object().ok_or(invalid)? {
        match k.as_str() {
            "name" | "schedule" => fields[k] = v.as_str().ok_or(invalid)?.trim().into(),
            "prompt" | "deliver" | "paused" | "paused_reason" | "skills" | "repeat"
            | "timezone" => fields[k] = v.clone(),
            _ => return Err((400, "unsupported_job_field")),
        }
    }
    if !fields["name"].is_string() || !fields["schedule"].is_string() {
        return Err(invalid);
    }
    validate_fields(&fields)?;
    validate_prompt(
        fields
            .get("prompt")
            .map_or(Some(""), Value::as_str)
            .ok_or(invalid)?,
    )?;
    crate::cron::jobs_invariants::validate_pause_options(
        fields.get("paused").unwrap_or(&Value::Bool(false)),
        &fields["paused_reason"],
    )
    .map_err(|_| invalid)?;
    Ok(fields)
}
fn job_error(reason: String) -> (u16, &'static str) {
    if reason == crate::cron::jobs::EMPTY_PAYLOAD_ERROR
        || [
            "timezone must",
            "Invalid ",
            "Expected ",
            "Cannot ",
            "Unknown ",
            "Requested ",
            "Cron job field",
            "Blocked",
            "Schedule",
            "Unrecognized",
            "Invalid:",
            "Timezone",
            "Cron expression",
            "Could not parse",
            "No prompt",
        ]
        .iter()
        .any(|s| reason.starts_with(s))
    {
        (400, "invalid_job")
    } else {
        (500, "cron_store_error")
    }
}
fn public_job(mut job: Value) -> Value {
    // Never return credentials, endpoint URLs, local paths, worker claims,
    // delivery addresses, execution logs, or transient manual-run prompts.
    if let Some(row) = job.as_object_mut() {
        row.retain(|key, v| match key.as_str() {
            "id" | "name" | "prompt" | "skill" | "schedule_display" | "state" | "paused_at"
            | "paused_reason" | "created_at" | "next_run_at" | "last_run_at" | "last_status"
            | "timezone" | "manual_run_at" => v.is_null() || v.is_string(),
            "enabled" => v.is_boolean(),
            "skills" => v
                .as_array()
                .is_some_and(|items| items.iter().all(Value::is_string)),
            "schedule" | "repeat" => {
                if let Some(fields) = v.as_object_mut() {
                    fields.retain(|k, field| {
                        matches!(
                            k.as_str(),
                            "kind"
                                | "display"
                                | "expr"
                                | "minutes"
                                | "run_at"
                                | "times"
                                | "completed"
                        ) && (field.is_string() || field.is_number() || field.is_null())
                    });
                    true
                } else {
                    false
                }
            }
            "deliver" => v.as_str() == Some("local"),
            _ => false,
        });
    }
    job
}
