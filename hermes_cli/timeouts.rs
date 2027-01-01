//! Timeout resolution from local configuration and an already-loaded provider profile.
use serde_json::Value;
use std::collections::BTreeSet;

fn positive(raw: &Value) -> Option<f64> {
    let seconds = match raw {
        Value::String(s) => s.trim().parse().ok()?,
        Value::Bool(true) => 1.0,
        _ => raw.as_f64()?,
    };
    (seconds.is_finite() && seconds > 0.0).then_some(seconds)
}

pub struct Timeouts<'a> {
    pub config: &'a Value,
    pub profile: &'a Value,
    pub effective_user_config: &'a Value,
    pub provider: &'a str,
    pub model: Option<&'a str>,
    pub environment_keys: &'a BTreeSet<String>,
}

impl Timeouts<'_> {
    pub fn local_stale(&self, env: &std::collections::BTreeMap<String, String>) -> f64 {
        self.get_provider_default_stale_timeout(true)
            .or_else(|| {
                env.get("AMATERAS_LOCAL_STREAM_STALE_TIMEOUT")?
                    .trim()
                    .parse::<f64>()
                    .ok()
                    .filter(|v| v.is_finite() && *v > 0.)
            })
            .or_else(|| positive(&self.config["agent"]["local_stream_stale_timeout"]))
            .unwrap_or(900.)
    }

    fn configured(&self, model_key: &str, provider_key: &str) -> Option<f64> {
        if self.provider.is_empty() {
            return None;
        }
        let provider = &self.config["providers"][self.provider];
        self.model
            .filter(|m| !m.is_empty())
            .and_then(|m| positive(&provider["models"][m][model_key]))
            .or_else(|| positive(&provider[provider_key]))
    }

    fn declared(&self, field: &str) -> Option<f64> {
        if self.provider.is_empty() {
            return None;
        }
        positive(&self.profile[field]).filter(|n| n.is_finite())
    }

    fn request_override(&self) -> Option<f64> {
        self.configured("timeout_seconds", "request_timeout_seconds")
    }

    pub fn get_provider_request_timeout(&self, streaming: bool) -> Option<f64> {
        let value = self.request_override();
        if value.is_some()
            || self.environment_keys.contains("AMATERAS_API_TIMEOUT")
            || (streaming
                && self
                    .environment_keys
                    .contains("AMATERAS_STREAM_READ_TIMEOUT"))
        {
            value
        } else {
            self.declared("request_timeout_seconds")
        }
    }

    pub fn get_stream_read_timeout(&self, request: f64, stale: Option<f64>, local: bool) -> f64 {
        if self.request_override().is_some() {
            return request;
        }
        request
            .max(stale.filter(|n| n.is_finite()).unwrap_or(0.0))
            .max(if local { 1800.0 } else { 0.0 })
    }

    pub fn get_provider_stale_timeout(&self) -> Option<f64> {
        self.configured("stale_timeout_seconds", "stale_timeout_seconds")
    }

    pub fn get_provider_default_stale_timeout(&self, local: bool) -> Option<f64> {
        let declared = self.declared("stale_timeout_seconds")?;
        let chosen = self.effective_user_config["agent"]
            .get("local_stream_stale_timeout")
            .is_some();
        if local
            && (chosen
                || self
                    .environment_keys
                    .contains("AMATERAS_LOCAL_STREAM_STALE_TIMEOUT"))
        {
            None
        } else {
            Some(declared)
        }
    }
}

crate::hermes_cli::config::readers! {
    Config {
        providers => {},
    }
    ProviderConfig {
        models => {},
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Agent {
        local_stream_stale_timeout ["local_stream_stale_timeout"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Config {
        providers => {},
    }
    ProviderConfig {
        models => {},
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn model_precedes_provider_and_local_floor() {
        let env = BTreeSet::from(["AMATERAS_STREAM_READ_TIMEOUT".into()]);
        let config = json!({"providers":{"p":{"request_timeout_seconds":40,
            "models":{"m":{"timeout_seconds":"12"}}}}});
        let profile = json!({"request_timeout_seconds":3,"stale_timeout_seconds":8});
        let user = json!({"agent":{"local_stream_stale_timeout":null}});
        let mut t = Timeouts {
            config: &config,
            profile: &profile,
            provider: "p",
            model: Some("m"),
            effective_user_config: &user,
            environment_keys: &env,
        };
        assert_eq!(t.get_provider_request_timeout(true), Some(12.0));
        assert_eq!(t.get_stream_read_timeout(12.0, Some(90.0), true), 12.0);
        t.model = None;
        assert_eq!(t.get_provider_request_timeout(false), Some(40.0));
        t.config = &Value::Null;
        assert_eq!(t.get_provider_request_timeout(true), None);
        assert_eq!(t.get_provider_request_timeout(false), Some(3.0));
        assert_eq!(
            t.get_stream_read_timeout(10.0, Some(f64::NAN), true),
            1800.0
        );
        assert_eq!(t.get_provider_default_stale_timeout(true), None);
    }
}
