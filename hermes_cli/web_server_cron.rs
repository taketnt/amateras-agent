use serde_json::Value;
pub fn optional_text(text: &str, strip_slash: bool) -> Option<&str> {
    let s = text.trim();
    let s = if strip_slash {
        s.trim_end_matches('/')
    } else {
        s
    };
    (!s.is_empty()).then_some(s)
}
pub fn string_list(value: &Value, keep_empty: bool) -> Option<Vec<String>> {
    let values: Vec<_> = match value {
        Value::String(s) => s.split([',', '\n']).collect(),
        Value::Array(a) => a.iter().filter_map(Value::as_str).collect(),
        _ => return None,
    };
    let checked: Vec<_> = values
        .into_iter()
        .filter_map(|s| optional_text(s, false))
        .map(str::to_owned)
        .collect();
    (keep_empty || !checked.is_empty()).then_some(checked)
}

crate::hermes_cli::config::readers! {
    LoadConfig {
        cron_provider ["cron", "provider"] => "",
    }
    ProfileCfg {
        platforms_api_server_extra ["platforms", "api_server", "extra"],
    }
}

crate::native::inputs::fields! {
    Body {
        claimed,
        error || "cron run refused by the gateway",
    }
    Extra {
        port || 0,
    }
}

pub const FIRE_HANDOFF_TIMEOUT_SECONDS: f64 = 10.0;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Existing {
        enabled_toolsets,
    }
    Profile {
        name || "",
    }
}

crate::native::inputs::required! {
    Updates {
        enabled_toolsets,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Updates {
        enabled_toolsets ["enabled_toolsets"],
        pinned ["pinned"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Data {
        desired_state,
    }
    Effective {
        base_url,
        deliver,
        failure_deliver,
        prompt,
        provider,
    }
    Extra {
        key,
    }
    Job {
        no_agent,
        prompt,
        script,
        skill,
        skills,
    }
}

crate::native::inputs::edits! {
    Updates {
        pop_enabled_toolsets remove ["enabled_toolsets"],
    }
}

crate::native::inputs::checks! {
    Data {
        desired_state_is_stopped ["desired_state"] eq => "stopped",
    }
    Job {
        has_no_agent ["no_agent"] truthy,
    }
}

use crate::cron::{
    job_args::{self, EndpointPolicy},
    job_definition::{JobStore, JOB_DEFINITION_FIELDS},
    jobs::CronStore,
    prompt_scan::scan_cron_prompt,
    scheduler_script::resolve_script_path,
};
use serde_json::json;

/// Configuration and delivery visibility are scoped to the owning profile.
pub trait DashboardPolicy {
    type Endpoints: EndpointPolicy;
    fn endpoints(&self, profile: &str) -> &Self::Endpoints;
    fn delivery_profile(&self, owner: &str, target: &str) -> Option<bool>;
    fn model_pin(&self, _owner: &str) -> Option<(String, String)> {
        None
    }
    /// The host must atomically claim this exact job before dispatching it.
    fn fire(&self, _owner: &str, _job: &Value, _force: bool) -> Result<bool, u16> {
        Err(503)
    }
    fn changed(&self, _owner: &str) {}
}

fn list(value: &Value, keep_empty: bool) -> Result<Value, u16> {
    if value.is_null() {
        return Ok(Value::Null);
    }
    if !(value.is_string()
        || value
            .as_array()
            .is_some_and(|a| a.iter().all(Value::is_string)))
    {
        return Err(400);
    }
    Ok(json!(string_list(value, keep_empty)))
}
fn editable(key: &str) -> bool {
    matches!(key, "repeat" | "pinned")
        || JOB_DEFINITION_FIELDS.contains(&key)
            && !matches!(key, "origin" | "schedule_display" | "jitter_seconds")
            && !key.starts_with('_')
            && key != "enabled_toolsets_defaulted"
}
fn script(store: &CronStore, s: &str) -> Result<Value, u16> {
    let home = store.cron_dir().parent().ok_or(503u16)?;
    let path = resolve_script_path(home, s).map_err(|_| 400u16)?;
    let name = path
        .strip_prefix(home.join("scripts"))
        .ok()
        .and_then(|p| p.to_str())
        .ok_or(400u16)?;
    Ok(name.into())
}
fn text(v: &Value) -> Result<&str, u16> {
    match v {
        Value::Null => Ok(""),
        Value::String(s) => Ok(s.trim()),
        _ => Err(400),
    }
}

/// Called with the store lease held for the entire validation and write.
pub fn dashboard_fields(
    store: &CronStore,
    owner: &str,
    policy: &impl DashboardPolicy,
    existing: Option<&Value>,
    body: &Value,
) -> Result<Value, u16> {
    let creating = existing.is_none();
    let mut fields = body.as_object().cloned().ok_or(422u16)?;
    if creating {
        super::web_models::validate("CronJobCreate", body).map_err(|_| 422u16)?;
        let (_, schema) = super::web_models::schema("CronJobCreate").ok_or(503u16)?;
        if body["repeat"].as_i64().is_some_and(|n| n < 1) {
            return Err(400);
        }
        fields.retain(|k, _| schema.iter().any(|f| f.name == k));
        fields.entry("deliver").or_insert(json!("local"));
    } else if !fields.keys().all(|k| editable(k)) {
        return Err(400);
    }
    for (k, v) in fields.iter_mut() {
        match k.as_str() {
            "provider" | "model" | "base_url" | "workdir" | "timezone" => {
                *v = json!(optional_text(text(v)?, k == "base_url"))
            }
            "script" | "monitor_script" => {
                *v = match optional_text(text(v)?, false) {
                    None => Value::Null,
                    Some(s) => script(store, s)?,
                }
            }
            "context_from" | "enabled_toolsets" | "skills" => {
                *v = list(v, k == "enabled_toolsets")?
            }
            "prompt" | "name" | "skill" | "schedule" | "monitor_url" | "reasoning_effort" => {
                text(v)?;
            }
            "pinned" | "no_agent" if !v.is_boolean() => return Err(400),
            "deliver" | "failure_deliver" => {
                list(v, false)?;
                let target = job_args::normalize_deliver_param(v);
                if job_args::validate_bot_chat_deliver(target.as_deref(), |p| {
                    policy.delivery_profile(owner, p)
                })
                .is_some()
                {
                    return Err(400);
                }
                *v = if k == "deliver" {
                    target.unwrap_or_else(|| "local".into()).into()
                } else {
                    json!(target)
                };
            }
            _ => {}
        }
    }
    if let Some(pin) = fields.remove("pinned") {
        let pair = if pin == true {
            Some(
                policy
                    .model_pin(owner)
                    .filter(|(p, m)| !p.trim().is_empty() && !m.trim().is_empty())
                    .ok_or(400u16)?,
            )
        } else {
            None
        };
        fields.insert("provider".into(), json!(pair.as_ref().map(|p| &p.0)));
        fields.insert("model".into(), json!(pair.map(|p| p.1)));
    }
    if let Some(job) = existing {
        if fields.get("enabled_toolsets").is_some_and(Value::is_null)
            && job["enabled_toolsets"] == json!([])
        {
            fields.remove("enabled_toolsets");
        }
    }
    if let Some(refs) = fields.get("context_from").and_then(Value::as_array) {
        let rows = store.snapshot().map_err(|_| 503u16)?;
        for item in refs {
            let id = text(item)?;
            if !id.eq_ignore_ascii_case("self") && !rows.iter().any(|j| j["id"] == id) {
                return Err(400);
            }
        }
    }
    if let Some(prompt) = fields.get("prompt") {
        scan_cron_prompt(text(prompt)?).map_err(|_| 400u16)?;
    }
    let mut effective = existing.cloned().unwrap_or_else(|| json!({}));
    let map = effective.as_object_mut().ok_or(503u16)?;
    if fields.contains_key("skills") || fields.contains_key("skill") {
        map.remove("skills");
        map.remove("skill");
    }
    map.extend(fields.clone());
    if creating
        || ["script", "skills", "skill", "prompt", "no_agent"]
            .iter()
            .any(|k| fields.contains_key(*k))
    {
        let has_script = !text(&effective["script"])?.is_empty();
        if !has_script
            && (effective["no_agent"] == true
                || text(&effective["prompt"])?.is_empty()
                    && job_args::canonical_skills(&effective["skill"], &effective["skills"])
                        .is_empty())
        {
            return Err(400);
        }
    }
    if job_args::validate_cron_base_url(
        effective["provider"].as_str(),
        effective["base_url"].as_str(),
        policy.endpoints(owner),
    )
    .is_some()
    {
        return Err(400);
    }
    Ok(Value::Object(fields))
}
