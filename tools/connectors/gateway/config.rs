use crate::gateway::session_context::SessionContext;
use serde_json::{json, Value};
use std::collections::BTreeSet;
pub const MAX_CALLS_PER_DISPATCH: usize = 10;
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConnectorConfig {
    pub enabled: bool,
    pub disabled_connectors: BTreeSet<String>,
}
impl ConnectorConfig {
    pub fn from_raw(raw: &Value) -> Self {
        let enabled = raw.as_bool().unwrap_or_else(|| match &raw["enabled"] {
            Value::Bool(b) => *b,
            Value::Number(n) => n.as_f64() != Some(0.),
            Value::String(s) => !matches!(
                s.trim().to_lowercase().as_str(),
                "false" | "0" | "no" | "off" | ""
            ),
            _ => true,
        });
        let disabled_connectors = match &raw["disabled_connectors"] {
            Value::String(s) => s
                .split(',')
                .map(|s| s.trim().to_lowercase())
                .filter(|s| !s.is_empty())
                .collect(),
            Value::Array(a) => a
                .iter()
                .map(|v| {
                    v.as_str()
                        .map(str::to_owned)
                        .unwrap_or_else(|| v.to_string())
                        .trim()
                        .to_lowercase()
                })
                .filter(|s| !s.is_empty())
                .collect(),
            _ => BTreeSet::new(),
        };
        Self {
            enabled,
            disabled_connectors,
        }
    }
    pub fn connector_allowed(&self, name: &str) -> bool {
        !self
            .disabled_connectors
            .contains(&name.trim().to_lowercase())
    }
    pub fn connectors_available(&self, local_permission: bool) -> bool {
        self.enabled && local_permission
    }
}
pub fn load_config(cfg: &Value) -> ConnectorConfig {
    ConnectorConfig::from_raw(&cfg["tools"]["connectors"])
}
pub trait ConfigStore {
    type Version;
    fn read(&self) -> Result<(Self::Version, Value), String>;
    fn patch(&mut self, version: Self::Version, change: Value) -> Result<bool, String>;
}
pub fn set_connector_allowed(
    store: &mut impl ConfigStore,
    connector: &str,
    allowed: bool,
) -> Result<(), String> {
    let key = connector.trim().to_lowercase();
    if key.is_empty() {
        return Err("Missing connector".into());
    }
    for _ in 0..5 {
        let (version, cfg) = store.read()?;
        let mut settings = load_config(&cfg);
        if allowed {
            settings.disabled_connectors.remove(&key);
        } else {
            settings.disabled_connectors.insert(key.clone());
        }
        let change = if cfg["tools"]["connectors"].is_object() {
            json!({"tools.connectors.disabled_connectors":settings.disabled_connectors})
        } else {
            json!({"tools.connectors":{"enabled":settings.enabled,"disabled_connectors":settings.disabled_connectors}})
        };
        if store.patch(version, change)? {
            return Ok(());
        }
    }
    Err("Configuration version conflict".into())
}
pub fn operation_session_key<'a>(ctx: &'a SessionContext, id: &'a str) -> &'a str {
    let k = ctx.bound_session_key();
    if k.is_empty() {
        id
    } else {
        k
    }
}
pub fn session_platform(ctx: &SessionContext) -> String {
    let p = ctx.bound_session_env("AMATERAS_SESSION_PLATFORM");
    (if p.is_empty() {
        ctx.bound_session_env("AMATERAS_SESSION_SOURCE")
    } else {
        p
    })
    .trim()
    .to_lowercase()
}
crate::hermes_cli::config::readers! {
    Cfg {
        tools,
    }
    ToolsCfg {
        connectors,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    ConnectorConfig {
        enabled => true,
        disabled_connectors => [],
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Raw {
        disabled_connectors,
        enabled,
    }
}

crate::native::inputs::required! {
    Failure {
        error_code,
        retry_after,
        retryable,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cfg {
        tools,
    }
    Tools {
        connectors,
    }
    ToolsCfg {
        connectors,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn normalize_disabled() {
        let c =
            ConnectorConfig::from_raw(&json!({"enabled":"Off","disabled_connectors":" A, a, B ,"}));
        assert!(!c.connectors_available(true));
        assert_eq!(c.disabled_connectors.len(), 2);
        assert!(!c.connector_allowed(" A"));
    }
}
