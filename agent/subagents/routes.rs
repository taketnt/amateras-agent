//! Route decisions use preloaded, trusted local configuration only.
use super::registry::Check;
use serde_json::{json, Value};
const RESERVED: [&str; 15] = [
    "goal",
    "context",
    "index",
    "output_schema",
    "images",
    "group",
    "role",
    "toolsets",
    "acp_command",
    "acp_args",
    "provider",
    "model",
    "base_url",
    "api_key",
    "api_mode",
];
pub fn valid_parameter(name: &str) -> bool {
    !RESERVED.contains(&name)
        && name.len() <= 64
        && name.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}
pub fn schema_extension(schema: &Value) -> Value {
    let mut out = json!({});
    for (name, spec) in schema.as_object().into_iter().flatten() {
        if valid_parameter(name) && spec.is_object() {
            out[name.as_str()] = spec.clone()
        }
    }
    out
}
#[derive(Clone, Debug)]
pub struct TaskRoute {
    pub backend: String,
    pub label: Option<String>,
    pub model: String,
    pub reasoning_effort: Option<String>,
    pub instructions: Option<String>,
    pub toolsets: Vec<String>,
}
impl TaskRoute {
    pub fn report(&self) -> Option<Value> {
        if self.backend == "default" && self.label.is_none() {
            return None;
        }
        let mut route = json!({"backend":self.backend});
        if let Some(label) = &self.label {
            route["label"] = json!(label)
        }
        Some(route)
    }
    pub fn refused_entry(&self, index: usize, error: &str) -> Value {
        let mut route = self
            .report()
            .unwrap_or_else(|| json!({"backend":self.backend}));
        route["refused"] = json!(true);
        json!({"task_index":index,"status":"error","summary":null,"error":error,"api_calls":0,"duration_seconds":0,"route":route})
    }
}
/// Restrict selection to a host-approved backend and an explicit tool subset.
/// Endpoint URLs, credentials, request overrides and fallback chains are never carried.
pub fn route_for_config(
    backend: &str,
    route: &Value,
    enabled: &[String],
    allowed_tools: &[String],
) -> Check<TaskRoute> {
    if !route.is_object() || backend.is_empty() || !enabled.iter().any(|n| n == backend) {
        return Err("backend not enabled");
    }
    let model = route["model"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .ok_or("missing model")?;
    let mut toolsets = vec![];
    if let Some(raw) = route.get("toolsets").filter(|v| !v.is_null()) {
        for name in raw.as_array().ok_or("invalid toolsets")? {
            let name = name.as_str().ok_or("invalid toolset")?;
            if !allowed_tools.iter().any(|s| s == name) {
                return Err("toolset not authorized");
            }
            toolsets.push(name.to_owned())
        }
    }
    let field = |k: &str| {
        route[k]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    };
    Ok(TaskRoute {
        backend: backend.into(),
        model: model.into(),
        label: field("label"),
        reasoning_effort: field("reasoning_effort"),
        instructions: field("instructions"),
        toolsets,
    })
}
pub fn validate_parameters(task: &Value, schema: &Value) -> Check<()> {
    for (k, v) in task.as_object().ok_or("invalid task")? {
        if matches!(
            k.as_str(),
            "goal"
                | "context"
                | "index"
                | "output_schema"
                | "group"
                | "role"
                | "images"
                | "toolsets"
        ) {
            continue;
        }
        let spec = &schema[k.as_str()];
        if !valid_parameter(k) || !spec.is_object() {
            return Err("undeclared task parameter");
        }
        if spec["enum"].as_array().is_some_and(|a| !a.contains(v)) {
            return Err("task parameter outside enum");
        }
    }
    Ok(())
}

crate::hermes_cli::config::readers! {
    Cfg {
        model,
        providers,
        custom_providers,
    }
    ModelCfg {
        default,
        model,
        provider,
    }
    Config {
        fallback_providers,
        reasoning_effort,
    }
}

crate::native::patterns::compiled!(PARAM_NAME_PATTERN, r#"^[a-z][a-z0-9_]{0,63}$"#);

crate::native::inputs::fields! {
    @module result_inputs;
    Task {
        context,
        goal,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    ModelCfg {
        provider || "",
    }
    Route {
        fallback_providers,
        instructions,
        label,
        profile,
        reasoning_effort,
        service_tier,
        toolsets,
    }
    Schema {
        enum_field ["enum"],
    }
}

crate::native::inputs::required! {
    Backup {
        model,
    }
    Request {
        target_model,
    }
    Route {
        profile,
        service_tier,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    ModelCfg {
        default_or_model ["default", "model"],
    }
    Route {
        profile_or_fallback_providers ["profile", "fallback_providers"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cfg {
        custom_providers,
        model,
        providers,
    }
    Config {
        fallback_providers,
        reasoning_effort,
    }
    ModelCfg {
        default_field ["default"],
        model,
    }
    Rt {
        api_mode,
        args || [],
        base_url,
        command,
        model || null,
        provider,
        request_overrides || {},
        requested_provider || "",
    }
}

crate::native::inputs::checks! {
    Route {
        fallback_providers_is_not_null ["fallback_providers"] ne => null,
        has_profile ["profile"] truthy,
    }
    Rt {
        provider_is_custom ["provider"] eq => "custom",
    }
}

crate::native::inputs::normalized! {
    ModelCfg {
        provider_strip ["provider"] trim true true => "",
    }
    Rt {
        requested_provider_strip ["requested_provider"] trim true true => "",
    }
}
