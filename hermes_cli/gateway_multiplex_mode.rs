//! Resolve host ownership separately from a profile's opt-in to standalone operation.
use super::gateway_multiplex_served::LiveDefault;
use crate::utils::booleans::{parse_bool, parse_bool_token};
use serde_json::Value;

pub fn explicit_multiplex_flag(config: &Value, override_flag: Option<bool>) -> Option<bool> {
    override_flag.or_else(|| {
        let raw = if config["multiplex_profiles"].is_null() {
            &config["gateway"]["multiplex_profiles"]
        } else {
            &config["multiplex_profiles"]
        };
        match raw {
            Value::Null => None,
            Value::String(s) => Some(parse_bool_token(s).unwrap_or(true)),
            Value::Array(a) => Some(!a.is_empty()),
            Value::Object(o) => Some(!o.is_empty()),
            value => Some(parse_bool(value, false)),
        }
    })
}

pub fn host_serves_named_profile(standalone: bool, explicit: Option<bool>) -> Option<bool> {
    if standalone {
        Some(false)
    } else {
        explicit.filter(|v| *v)
    }
}

pub fn default_gateway_multiplexes(live: Option<&LiveDefault>, explicit: Option<bool>) -> bool {
    live.and_then(LiveDefault::recorded_served_profiles)
        .map_or_else(|| explicit.is_some(), |profiles| !profiles.is_empty())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MultiplexDecision {
    pub enabled: bool,
    pub source: &'static str,
    pub reason: String,
}

pub fn resolve_multiplex_mode(
    explicit: Option<bool>,
    standalone: bool,
    preflight: impl FnOnce() -> Result<Option<String>, String>,
) -> MultiplexDecision {
    let (enabled, source, reason) = if standalone {
        (false, "guard", "standalone profile".into())
    } else if explicit == Some(true) {
        (true, "config", String::new())
    } else {
        match preflight() {
            Err(e) => (false, "guard", format!("preflight failed ({e})")),
            Ok(Some(reason)) if !reason.is_empty() => (false, "guard", reason),
            _ if explicit == Some(false) => (
                true,
                "retired-opt-out",
                "Use gateway.standalone for an independent profile".into(),
            ),
            _ => (true, "default", "gateway.multiplex_profiles unset".into()),
        }
    };
    MultiplexDecision {
        enabled,
        source,
        reason,
    }
}

crate::hermes_cli::config::readers! {
    Cfg {
        gateway,
        multiplex_profiles,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Record {
        gateway_state,
        multiplex_standalone_reason,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    GatewaySection {
        multiplex_profiles,
    }
    Section {
        multiplex_profiles,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cfg {
        gateway,
        multiplex_profiles,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn standalone_and_preflight_precede_retired_opt_out() {
        assert!(!resolve_multiplex_mode(Some(true), true, || panic!()).enabled);
        assert!(!resolve_multiplex_mode(None, false, || Err("unknown".into())).enabled);
        assert_eq!(
            resolve_multiplex_mode(Some(false), false, || Ok(None)).source,
            "retired-opt-out"
        );
        assert_eq!(host_serves_named_profile(false, Some(false)), None);
    }

    #[test]
    fn precedence_and_absence_are_distinct() {
        let config = json!({"multiplex_profiles":"off","gateway":{"multiplex_profiles":true}});
        assert_eq!(explicit_multiplex_flag(&config, None), Some(false));
        assert_eq!(explicit_multiplex_flag(&config, Some(true)), Some(true));
        assert!(!default_gateway_multiplexes(None, None));
        assert!(default_gateway_multiplexes(None, Some(false)));
    }
}
