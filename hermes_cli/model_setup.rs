//! Local-only model configuration for explicit provider selections.
use super::{
    config_model_section::normalize_root_model_keys,
    model_data_policy_guard::{data_training_warning, DataTrainingWarning},
};
use crate::providers::base::{contains_secrets, hostname};
use serde_json::{json, Value};

/// The host owns the authorized profile, its lock and local config writer.
pub trait SetupHost {
    fn load_config(&self) -> Result<Value, String>;
    fn save_config(&mut self, config: &Value) -> Result<(), String>;
    fn deactivate_provider(&mut self) -> Result<(), String>;
    fn confirm_training(&mut self, _warning: &DataTrainingWarning) -> bool {
        false
    }
    fn local_failure(&mut self, _class: &str) {}
}

pub fn persist_model_selection(
    host: &mut impl SetupHost,
    model: &str,
    provider: &str,
    base_url: Option<&str>,
    api_mode: Option<&str>,
) -> Result<Value, String> {
    let (provider, model) = super::model_assignment::validated_main_model_selection(
        provider,
        model,
        base_url,
        &[],
        false,
    )?;
    let (provider, model) = (provider.as_str(), model.as_str());
    if let Some(warning) = data_training_warning(model, Some(provider), base_url) {
        if !host.confirm_training(&warning) {
            return Err("model data policy was not accepted".into());
        }
    }
    let mut cfg = normalize_root_model_keys(&host.load_config()?);
    if !cfg.is_object() {
        return Err("invalid configuration".into());
    }
    let mut section = cfg["model"].as_object().cloned().unwrap_or_default();
    let switched = section.get("provider").and_then(Value::as_str) != Some(provider);
    for field in [
        "api_key",
        "api",
        "key_env",
        "api_key_env",
        "key_cmd",
        "model",
        "name",
        "api_base",
    ] {
        section.remove(field);
    }
    if switched
        || base_url
            .is_some_and(|url| super::model_assignment::entry_points_elsewhere(&cfg["model"], url))
    {
        section.remove("headers");
        section.remove("extra_headers");
        section.remove("entra");
        section.remove("auth_mode");
        section.remove("base_url");
        section.remove("api_mode");
    }
    section.insert("default".into(), json!(model));
    section.insert("provider".into(), json!(provider));
    if let Some(url) = base_url {
        section.insert("base_url".into(), json!(url.trim()));
    }
    if let Some(mode) = api_mode {
        section.insert("api_mode".into(), json!(mode));
    }
    if let Some(value) = section.get("base_url") {
        let url = value.as_str().ok_or("invalid endpoint")?;
        if !url.is_empty() && (url.contains(['?', '#', '@']) || hostname(url).is_none()) {
            return Err("invalid or credential-bearing endpoint".into());
        }
    }
    let section = Value::Object(section);
    if contains_secrets(&section) {
        return Err("inline credentials are not allowed".into());
    }
    cfg["model"] = section.clone();
    host.save_config(&cfg)?;
    host.deactivate_provider()?;
    Ok(section)
}

pub fn note_setup_failure(host: &mut impl SetupHost, failure_class: &str) {
    host.local_failure(failure_class);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Host(Value, bool);
    impl SetupHost for Host {
        fn load_config(&self) -> Result<Value, String> {
            Ok(self.0.clone())
        }
        fn save_config(&mut self, cfg: &Value) -> Result<(), String> {
            self.0 = cfg.clone();
            Ok(())
        }
        fn deactivate_provider(&mut self) -> Result<(), String> {
            assert!(self.0["model"]["api_key"].is_null());
            self.1 = true;
            Ok(())
        }
    }

    #[test]
    fn switching_clears_credentials_and_old_endpoint() {
        let mut host = Host(
            json!({"model":{"provider":"custom","key_env":"VAR","api_key":"old","base_url":"old","context_length":99}}),
            false,
        );
        let saved = persist_model_selection(&mut host, "m", "anthropic", None, None).unwrap();
        assert_eq!(
            saved,
            json!({"provider":"anthropic","default":"m","context_length":99})
        );
        assert!(host.1);
    }

    #[test]
    fn normalizes_before_save_and_refuses_invalid_presets() {
        let mut host = Host(json!({"model":{"key_cmd":"old"}}), false);
        let saved =
            persist_model_selection(&mut host, "anthropic/claude-4.6", "anthropic", None, None)
                .unwrap();
        assert_eq!(saved["default"], "claude-4-6");
        assert!(saved.get("key_cmd").is_none());
        let before = host.0.clone();
        assert!(persist_model_selection(&mut host, "@preset/", "openrouter", None, None).is_err());
        assert_eq!(host.0, before);
    }

    #[test]
    fn refused_selections_do_not_save() {
        let mut host = Host(json!({}), false);
        for (model, provider, url) in [
            ("m-contributor", "custom", None),
            ("m", "unknown", None),
            ("m", "custom", Some("https://user@example.org")),
        ] {
            assert!(persist_model_selection(&mut host, model, provider, url, None).is_err());
        }
        assert_eq!(host.0, json!({}));
        assert!(!host.1);
    }
}
