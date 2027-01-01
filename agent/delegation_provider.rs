use serde_json::{Map, Value};
pub const RESERVED_TASK_PARAMETERS: &[&str] = &[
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
pub const ROUTE_KEYS: &[&str] = &[
    "model",
    "provider",
    "base_url",
    "api_mode",
    "reasoning_effort",
    "service_tier",
    "profile",
    "label",
    "instructions",
    "toolsets",
];
pub type Fields = Map<String, Value>;
pub struct RouteContext<'a> {
    pub source: &'a str,
    pub owner_chat: Option<bool>,
    pub cron: bool,
}
pub trait DelegationProvider: Send + Sync {
    fn name(&self) -> &str;
    fn label(&self) -> &str {
        self.name()
    }
    fn settings<'a>(&self, config: &'a Value) -> Option<&'a Fields> {
        config["backends"][self.name()].as_object()
    }
    fn summary(&self) -> &str {
        ""
    }
    fn route_keys(&self) -> &[&str] {
        &[]
    }
    fn is_available(&self) -> bool;
    fn task_parameters(&self, _config: &Value) -> Fields {
        Fields::new()
    }
    fn route_task(
        &self,
        task: &Fields,
        config: &Value,
        scope: &RouteContext<'_>,
    ) -> Result<Fields, String>;
}
pub fn checked_route(
    provider: &dyn DelegationProvider,
    task: &Fields,
    config: &Value,
    scope: &RouteContext<'_>,
) -> Result<Fields, String> {
    if !provider.is_available() {
        return Err("delegation backend unavailable".into());
    }
    if provider
        .task_parameters(config)
        .keys()
        .any(|k| RESERVED_TASK_PARAMETERS.contains(&k.as_str()))
    {
        return Err("reserved task parameter".into());
    }
    let route = provider.route_task(task, config, scope)?;
    if route.keys().any(|key| {
        !ROUTE_KEYS.contains(&key.as_str()) || !provider.route_keys().contains(&key.as_str())
    }) {
        return Err("unsupported routing field".into());
    }
    Ok(route)
}

crate::hermes_cli::config::readers! {
    Config {
        backends,
    }
}

crate::native::failure::named! {
    DelegationRouteError: ["ValueError", "Exception"],
}

crate::native::inputs::fields! {
    @module option_inputs;
    Config {
        backends,
    }
}
