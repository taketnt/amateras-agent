//! Default delegation uses the parent route when no overrides are supplied.
use crate::agent::delegation_provider::{DelegationProvider, Fields, RouteContext, ROUTE_KEYS};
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
        Self::route(config).map(Value::Object)
    }
    fn route(config: &Value) -> Result<Fields, String> {
        let mut route = config
            .as_object()
            .ok_or("delegation configuration must be an object")?
            .clone();
        for key in ["service_tier", "instructions", "toolsets"] {
            route.remove(key);
        }
        Ok(route)
    }
}
impl DelegationProvider for DefaultDelegationProvider {
    fn name(&self) -> &str {
        Self::name(self)
    }
    fn label(&self) -> &str {
        self.display_name()
    }
    fn summary(&self) -> &str {
        Self::summary(self)
    }
    fn is_available(&self) -> bool {
        true
    }
    fn route_keys(&self) -> &[&str] {
        ROUTE_KEYS
    }
    fn route_task(
        &self,
        _task: &Fields,
        config: &Value,
        _scope: &RouteContext<'_>,
    ) -> Result<Fields, String> {
        Self::route(config)
    }
}

pub fn register<T>(register_delegation_provider: impl FnOnce(DefaultDelegationProvider) -> T) -> T {
    register_delegation_provider(DefaultDelegationProvider)
}

#[cfg(test)]
mod compatibility_tests {
    use super::*;
    #[test]
    fn registered_default_route() {
        use crate::agent::{
            delegation_provider::{checked_route, Fields, RouteContext},
            delegation_registry::Registry,
        };
        use serde_json::json;
        let registry = Registry::default();
        let config = json!({"model":"test","provider":"local","toolsets":["x"],"instructions":"note","service_tier":"fast"});
        let p = registry.get_active_provider(&config).unwrap();
        assert_eq!(p.label(), "Default");
        assert_eq!(p.summary(), DefaultDelegationProvider.summary());
        let mut task = Fields::new();
        task.insert("model".into(), json!("override"));
        let scope = RouteContext {
            source: "cli",
            owner_chat: None,
            cron: false,
        };
        let route = checked_route(p, &task, &config, &scope).unwrap();
        assert_eq!(
            Value::Object(route),
            json!({"model":"test","provider":"local"})
        );
        assert!(config.get("toolsets").is_some());
        assert!(checked_route(p, &task, &json!({}), &scope)
            .unwrap()
            .is_empty());
        assert!(checked_route(p, &task, &json!({"unknown":true}), &scope).is_err());
    }
}
