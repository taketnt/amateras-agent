//! Default delegation uses the parent route when no overrides are supplied.
use serde_json::Value;

#[derive(Default, Clone, Copy)]
pub struct DefaultDelegationProvider;

impl DefaultDelegationProvider {
    pub fn name(&self) -> &'static str {
        "default"
    }
    pub fn display_name(&self) -> &'static str {
        "Default"
    }
    pub fn summary(&self) -> &'static str {
        "Every subagent uses delegation.model / delegation.provider, else the parent's model."
    }

    pub fn route_task(&self, _task: &Value, config: &Value) -> Result<Value, String> {
        let mut route = config
            .as_object()
            .ok_or("delegation configuration must be an object")?
            .clone();
        for key in ["service_tier", "instructions", "toolsets"] {
            route.remove(key);
        }
        Ok(Value::Object(route))
    }
}

pub fn register<T>(register_delegation_provider: impl FnOnce(DefaultDelegationProvider) -> T) -> T {
    register_delegation_provider(DefaultDelegationProvider)
}
