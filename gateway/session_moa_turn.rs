//! Metadata for an explicitly requested one-turn preset. No inference or dispatch.
use super::session_controls::{denied, fields, invalid, ControlResult};
use serde_json::{json, Value};
fn preset(value: &Value) -> ControlResult<&str> {
    value
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.len() <= 128 && !s.chars().any(char::is_control))
        .ok_or_else(invalid)
}
pub fn default_preset(config: &Value) -> &str {
    let m = &config["moa"];
    preset(&m["default_preset"])
        .ok()
        .filter(|s| m["presets"].get(*s).is_some())
        .unwrap_or("default")
}
pub fn moa_override(name: &str) -> ControlResult {
    let v = json!(name);
    Ok(
        json!({"provider":"moa","model":preset(&v)?,"base_url":"moa://local","api_mode":"chat_completions"}),
    )
}
pub fn admit_moa_turn(
    event: &mut Value,
    platform: &str,
    admitted: bool,
    name: &str,
) -> ControlResult<()> {
    if !event.is_object()
        || !admitted
        || platform == "local"
        || !super::platform_registry::core_ships_platform(platform)
    {
        return Err(denied());
    }
    let v = json!(name);
    event["_moa_preset"] = json!(preset(&v)?);
    Ok(())
}
pub fn stamp_moa_turn(event: &Value, envelope: &mut Value) -> ControlResult<()> {
    if !envelope.is_object() {
        return Err(invalid());
    }
    if let Some(v) = event.get("_moa_preset") {
        envelope["moa_turn_v1"] = json!({"preset":preset(v)?});
    }
    Ok(())
}
pub fn restore_moa_turn(envelope: &Value, event: &mut Value) -> ControlResult<()> {
    if !event.is_object() {
        return Err(invalid());
    }
    if let Some(v) = envelope.get("moa_turn_v1") {
        fields(v, &["preset"])?;
        event["_moa_preset"] = json!(preset(&v["preset"])?);
    }
    Ok(())
}
pub fn arm_admitted_moa(
    event: &Value,
    allowed: impl FnOnce(&str) -> bool,
) -> ControlResult<Option<Value>> {
    let Some(v) = event.get("_moa_preset") else {
        return Ok(None);
    };
    let name = preset(v)?;
    if !allowed(name) {
        return Err(denied());
    }
    Ok(Some(
        json!({"model_override":moa_override(name)?,"restore_after_turn":true,"evict_cached_agent":true}),
    ))
}
pub fn queue_busy_moa(
    event: &Value,
    prompt: &str,
    platform: &str,
    admitted: bool,
    name: &str,
    stop_epoch: u64,
    current_epoch: u64,
) -> ControlResult {
    if stop_epoch != current_epoch || prompt.trim().is_empty() {
        return Err(invalid());
    }
    let mut queued = event.clone();
    admit_moa_turn(&mut queued, platform, admitted, name)?;
    queued["text"] = json!(prompt.trim());
    Ok(json!({"event":queued,"stop_epoch":stop_epoch}))
}
