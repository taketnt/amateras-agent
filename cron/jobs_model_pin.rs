//! Pin a job to the effective main model and its durable provider identity.
use super::jobs_normalize::{normalize_job_optional_text, truthy};
use serde_json::Value;
use std::path::Path;

pub trait ModelPinConfig {
    /// Absent configuration is None. A backend failure returns its public error code.
    fn effective_config(&self, path: &Path) -> Result<Option<Value>, String>;
    fn runtime_provider(&self) -> Option<Value>;
    fn has_named_custom_provider(&self, name: &str) -> bool;
    fn canonical_custom_identity(&self, base_url: &str, requested: &str) -> Option<String>;
}

pub fn main_model_pin(
    home: &Path,
    config: &impl ModelPinConfig,
) -> Result<(Option<String>, Option<String>), String> {
    let cfg = config
        .effective_config(&home.join("config.yaml"))
        .map_err(|code| format!("cannot pin the job to the main model: {code}"))?
        .unwrap_or_default();
    let field = &cfg["model"];
    let selected = if field.is_object() {
        if truthy(&field["default"]) {
            &field["default"]
        } else {
            &field["model"]
        }
    } else {
        field
    };
    let Some(model) = normalize_job_optional_text(selected, false) else {
        return Ok((None, None));
    };
    let runtime = config.runtime_provider().unwrap_or_default();
    let mut provider = normalize_job_optional_text(&runtime["provider"], false);
    if provider
        .as_deref()
        .is_some_and(|s| s.eq_ignore_ascii_case("custom"))
    {
        let requested =
            normalize_job_optional_text(&runtime["requested_provider"], false).unwrap_or_default();
        if !requested.is_empty()
            && !matches!(requested.to_ascii_lowercase().as_str(), "auto" | "custom")
            && !config.has_named_custom_provider(&requested)
        {
            provider = Some(requested);
        } else if let Some(name) = config
            .canonical_custom_identity(runtime["base_url"].as_str().unwrap_or_default(), &requested)
            .filter(|s| !s.is_empty())
        {
            provider = Some(name);
        }
    }
    Ok((provider.map(|s| s.to_lowercase()), Some(model)))
}
crate::hermes_cli::config::readers! {
    Cfg {
        model,
    }
    ModelCfg {
        default,
        model,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Cfg {
        model || {},
    }
    Runtime {
        base_url || "",
        provider,
        requested_provider,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    ModelCfg {
        default_or_model ["default", "model"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    ModelCfg {
        default_field ["default"],
        model,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    struct Config(&'static str);
    impl ModelPinConfig for Config {
        fn effective_config(&self, path: &Path) -> Result<Option<Value>, String> {
            assert!(path.ends_with("config.yaml"));
            if self.0 == "failure" {
                return Err("offline".into());
            }
            Ok(Some(json!({"model":{"default":" X "}})))
        }
        fn runtime_provider(&self) -> Option<Value> {
            Some(json!({"provider":"custom","requested_provider":self.0}))
        }
        fn has_named_custom_provider(&self, name: &str) -> bool {
            name == "Prod"
        }
        fn canonical_custom_identity(&self, _: &str, _: &str) -> Option<String> {
            Some("Named".into())
        }
    }
    #[test]
    fn preserves_aliases_and_refuses_backend_failure() {
        for (requested, expected) in [("Prod", "named"), ("OLLAMA", "ollama"), ("auto", "named")] {
            assert_eq!(
                main_model_pin(Path::new("."), &Config(requested)).unwrap(),
                (Some(expected.into()), Some("X".into()))
            );
        }
        assert!(main_model_pin(Path::new("."), &Config("failure")).is_err());
    }
}
