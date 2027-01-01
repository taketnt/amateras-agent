//! Parse local selection hints without resolving credentials or starting a model.
use serde_json::{json, Value};
pub fn clean_request_string(v: &Value) -> Option<&str> {
    v.as_str().map(str::trim).filter(|s| !s.is_empty())
}
pub fn request_flag(v: &Value) -> Option<bool> {
    match v {
        Value::Bool(b) => Some(*b),
        Value::Number(n) => n.as_f64().map(|n| n != 0.),
        Value::String(s) => {
            let word = s.trim().to_ascii_lowercase();
            if super::api_server::matches_true_request_bool_strings(&word) {
                Some(true)
            } else if super::api_server::matches_false_request_bool_strings(&word) {
                Some(false)
            } else {
                None
            }
        }
        _ => None,
    }
}
pub fn coerce_request_bool(v: &Value, default: bool) -> bool {
    request_flag(v).unwrap_or(default)
}
pub fn request_reasoning_config(options: &Value) -> Option<Value> {
    let r = wire_inputs::ModelOptions(options).reasoning();
    let effort = clean_request_string(options.get("reasoning_effort").unwrap_or(&r["effort"]))
        .unwrap_or("")
        .to_ascii_lowercase();
    if r["enabled"] == false || effort == "none" {
        return Some(json!({"enabled":false}));
    }
    if matches!(
        effort.as_str(),
        "minimal" | "low" | "medium" | "high" | "xhigh" | "max" | "ultra" | "persistent"
    ) {
        return Some(json!({"enabled":true,"effort":effort}));
    }
    (r["enabled"] == true).then(|| json!({"enabled":true}))
}
pub fn request_service_tier(options: &Value) -> Option<Value> {
    if let Some(v) = options.get("service_tier") {
        return Some(if v.is_string() {
            json!(clean_request_string(v))
        } else {
            v.clone()
        });
    }
    options.get("fast").map(|v| {
        if coerce_request_bool(v, false) {
            json!("priority")
        } else {
            Value::Null
        }
    })
}
pub fn request_agent_overrides(
    body: &Value,
    virtual_model: Option<&str>,
    allow_bare_model: bool,
) -> Value {
    let mut out = json!({});
    let fields = wire_inputs::Body(body);
    let provider = clean_request_string(fields.provider());
    if let Some(p) = provider {
        out["requested_provider"] = json!(p);
    }
    if let Some(m) = clean_request_string(fields.model())
        .filter(|s| Some(*s) != virtual_model && (provider.is_some() || allow_bare_model))
    {
        out["requested_model"] = json!(m);
    }
    if fields.model_options().is_object() {
        out["model_options"] = fields.model_options().clone();
    }
    out
}
#[derive(Debug, PartialEq)]
pub struct RuntimeSelection {
    pub model: String,
    pub provider: String,
    pub reasoning: Option<Value>,
    pub service_tier: Option<Value>,
}
pub fn resolve_agent_runtime(
    defaults: &Value,
    session_override: Option<&Value>,
    session_model: Option<&str>,
    overrides: &Value,
    route: &Value,
    confirmed_runtime_lock: bool,
    allowed: impl FnOnce(&str, &str) -> bool,
) -> Result<RuntimeSelection, &'static str> {
    let session = session_override.filter(|_| !confirmed_runtime_lock);
    let bound = session_model.filter(|s| !s.trim().is_empty() && !confirmed_runtime_lock);
    let model = session
        .and_then(|s| clean_request_string(&s["model"]))
        .or(bound)
        .or_else(|| clean_request_string(&overrides["requested_model"]))
        .or_else(|| clean_request_string(&route["model"]))
        .or_else(|| clean_request_string(&defaults["model"]))
        .ok_or("model unavailable")?;
    let provider = if let Some(s) = session {
        clean_request_string(&s["provider"])
    } else if bound.is_some() {
        None
    } else {
        clean_request_string(&overrides["requested_provider"])
            .or_else(|| clean_request_string(&route["provider"]))
    };
    let provider = provider
        .or_else(|| clean_request_string(&defaults["provider"]))
        .ok_or("provider unavailable")?;
    if matches!(
        provider.to_ascii_lowercase().as_str(),
        "nous" | "nousresearch" | "nous-portal"
    ) || !allowed(provider, model)
    {
        return Err("route not permitted");
    }
    let options = &overrides["model_options"];
    let tier = request_service_tier(options);
    if tier
        .as_ref()
        .is_some_and(|v| !v.is_null() && !v.is_string())
    {
        return Err("invalid service_tier");
    }
    Ok(RuntimeSelection {
        model: model.into(),
        provider: provider.into(),
        reasoning: request_reasoning_config(options),
        service_tier: tier,
    })
}

crate::hermes_cli::config::readers! {
    RouteCfg {
        provider,
    }
}

crate::native::inputs::fields! {
    Body {
        model,
        model_options,
        provider,
    }
    ModelOptions {
        fast,
        reasoning,
        service_tier,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    ModelOptions {
        fast ["fast"],
        service_tier ["service_tier"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Reasoning {
        effort,
        enabled,
    }
    RouteCfg {
        provider,
    }
    SessionOverride {
        provider,
    }
}

crate::native::inputs::edits! {
    RuntimeKwargs {
        pop_fallback_notice remove ["_fallback_notice"] => null,
        pop_model remove ["model"] => null,
    }
}

crate::native::inputs::assign! {
    Overrides {
        set_model_options ["model_options"],
        set_requested_model ["requested_model"],
        set_requested_provider ["requested_provider"],
    }
}

/// Accept only per-turn controls. Model selection, capabilities, credentials
/// and transport policy are owned by the gateway host.
pub(super) fn local_turn_options(body: &Value) -> Result<Value, &'static str> {
    let invalid = "unsupported_request";
    let Some(options) = body.get("model_options") else {
        return Ok(Value::Null);
    };
    let mut out = json!({});
    for (name, value) in options.as_object().ok_or(invalid)? {
        match name.as_str() {
            "reasoning" => {
                for (key, setting) in value.as_object().ok_or(invalid)? {
                    match key.as_str() {
                        "enabled" if setting.is_boolean() => {}
                        "effort" if valid_effort(setting) => {}
                        _ => return Err(invalid),
                    }
                }
            }
            "reasoning_effort" if valid_effort(value) => {}
            "fast" if request_flag(value).is_some() => {}
            "service_tier"
                if value.is_null()
                    || value.as_str().is_some_and(|s| {
                        crate::agent::fast_mode::parse_exact_service_tier(s).is_ok()
                    }) => {}
            _ => return Err(invalid),
        }
    }
    if let Some(config) = request_reasoning_config(options) {
        out["reasoning_config"] = config;
    }
    if let Some(tier) = request_service_tier(options) {
        let name =
            crate::agent::fast_mode::parse_exact_service_tier(tier.as_str().unwrap_or_default())
                .map_err(|_| invalid)?;
        out["service_tier"] = if name.is_empty() {
            Value::Null
        } else {
            json!(name)
        };
    }
    if out.as_object().is_some_and(|m| m.is_empty()) {
        Ok(Value::Null)
    } else {
        Ok(out)
    }
}
fn valid_effort(v: &Value) -> bool {
    clean_request_string(v).is_some_and(|s| {
        matches!(
            s.to_ascii_lowercase().as_str(),
            "none"
                | "minimal"
                | "low"
                | "medium"
                | "high"
                | "xhigh"
                | "max"
                | "ultra"
                | "persistent"
        )
    })
}
