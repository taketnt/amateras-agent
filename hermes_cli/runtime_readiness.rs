//! Readiness of an already resolved route. No environment or credential reads.
use crate::gateway::session_readiness::ProfileProbe;
use crate::providers::ADOPTED_PROVIDERS;
use serde_json::{json, Value};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Credential {
    Missing,
    Usable,
    Callable,
    AwsSdk,
    Keyless,
    ExternalProcess,
}

pub struct Route {
    pub provider: String,
    pub model: Option<String>,
    pub source: String,
    pub credential: Credential,
    pub profile_local: bool,
}

pub fn runtime_has_credentials(runtime: &Route) -> bool {
    runtime.credential != Credential::Missing
}

pub fn readiness_failure(local_unavailable: bool) -> Value {
    if local_unavailable {
        json!({"ok":false,"error":"Local runtime unavailable","error_code":"local_runtime_unavailable"})
    } else {
        json!({"ok":false,"error":"Provider resolution failed"})
    }
}

/// Routes are in creation order, including explicitly configured fallback entries.
/// A named probe never borrows a successful fallback from another provider.
pub struct Readiness<'a> {
    pub profile: &'a str,
    pub config: &'a Value,
    pub routes: &'a [Route],
    pub configured: bool,
    pub strict_profile_scope: bool,
}

impl Readiness<'_> {
    pub fn check_runtime_readiness(&self, requested: Option<&str>) -> Value {
        let requested = requested.map(str::trim).filter(|s| !s.is_empty());
        let cfg = &self.config["model"];
        let configured_model = [cfg["default"].as_str(), cfg["model"].as_str(), cfg.as_str()]
            .into_iter()
            .flatten()
            .find(|s| !s.is_empty());
        let pin = requested.or_else(|| {
            cfg["provider"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
        });
        if pin.is_some_and(|name| name != "auto" && !ADOPTED_PROVIDERS.contains(&name)) {
            return readiness_failure(false);
        }
        let mut chosen = None;
        for r in self.routes {
            if !ADOPTED_PROVIDERS.contains(&r.provider.as_str())
                || requested.is_some_and(|s| s != r.provider)
                || (self.strict_profile_scope && !r.profile_local)
            {
                continue;
            }
            chosen = Some(r);
            if runtime_has_credentials(r) || requested.is_some() {
                break;
            }
        }
        let model = if requested.is_some() {
            configured_model.or_else(|| chosen.and_then(|r| r.model.as_deref()))
        } else {
            chosen.and_then(|r| r.model.as_deref()).or(configured_model)
        };
        let blamed = pin
            .filter(|s| *s != "auto")
            .or_else(|| chosen.map(|r| r.provider.as_str()))
            .unwrap_or("provider");
        let source = chosen.map(|r| r.source.as_str());
        let fail = |message: String| json!({"ok":false,"provider":blamed,"model":model,"source":source,"error":message});
        if !self.configured
            && chosen.is_some_and(|r| {
                r.provider == "bedrock"
                    && matches!(r.source.as_str(), "iam-role" | "aws-sdk-default-chain")
            })
        {
            return fail("No Amateras provider is configured.".into());
        }
        let Some(r) = chosen.filter(|r| runtime_has_credentials(r)) else {
            return fail(format!("No usable credentials found for {blamed}."));
        };
        json!({"ok":true,"provider":r.provider,"model":model,"source":source,"free_tier_route":false})
    }
}

impl ProfileProbe for Readiness<'_> {
    fn matches(&self, profile: &str, home: &str) -> bool {
        self.profile == home && self.profile == profile
    }

    fn configured(&self, home: &str) -> Result<bool, String> {
        if self.profile != home {
            return Err("profile_mismatch".into());
        }
        Ok(self.configured)
    }

    fn runtime(&self, home: &str, provider: Option<&str>) -> Result<Value, Value> {
        if self.profile != home {
            return Err(json!({"ok":false,"error":"profile_mismatch"}));
        }
        Ok(self.check_runtime_readiness(provider))
    }
}

crate::hermes_cli::config::readers! {
    Config {
        model,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    CfgModel {
        default_field ["default"],
        model || "",
        provider || "",
    }
    Runtime {
        base_url,
        command,
        model,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    CfgModel {
        default_or_model ["default", "model"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Config {
        model,
    }
}

crate::native::inputs::normalized! {
    CfgModel {
        provider_strip ["provider"] trim true true => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn named_probe_never_uses_fallback() {
        let routes = [
            Route {
                provider: "anthropic".into(),
                model: None,
                source: "local".into(),
                credential: Credential::Missing,
                profile_local: true,
            },
            Route {
                provider: "openrouter".into(),
                model: Some("other".into()),
                source: "local".into(),
                credential: Credential::Usable,
                profile_local: true,
            },
        ];
        let r = Readiness {
            profile: "p",
            config: &json!({"model":{"default":"primary","provider":"anthropic"}}),
            routes: &routes,
            configured: true,
            strict_profile_scope: true,
        };
        assert_eq!(r.check_runtime_readiness(None)["model"], "other");
        assert_eq!(r.check_runtime_readiness(Some("anthropic"))["ok"], false);
        assert!(r.runtime("other", None).is_err());
    }
}
