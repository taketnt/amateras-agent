//! Shared local model editing. The host owns authorization, locks and credentials.
use super::{
    chat_catalog::is_known_non_chat_model,
    model_data_policy_guard::DataTrainingWarning,
    model_setup::{persist_model_selection, SetupHost},
};
use crate::{
    agent::auxiliary_custom_credentials::valid_endpoint, providers::base::contains_secrets,
};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

pub use super::model_setup::note_setup_failure;

pub(super) fn field<'a>(row: &'a Value, key: &str) -> &'a str {
    row[key].as_str().unwrap_or_default().trim()
}

pub fn ensure_dict_section<'a>(cfg: &'a mut Value, key: &str) -> Result<&'a mut Value, String> {
    if !cfg.is_object() {
        return Err("Invalid configuration".into());
    }
    if !cfg[key].is_object() {
        cfg[key] = json!({});
    }
    Ok(&mut cfg[key])
}

pub fn load_config_model_section(host: &impl SetupHost) -> Result<Value, String> {
    let mut cfg = super::config_model_section::normalize_root_model_keys(&host.load_config()?);
    if !cfg.is_object() {
        return Err("Invalid configuration".into());
    }
    if let Some(name) = cfg["model"].as_str() {
        cfg["model"] = json!({"default":name});
    }
    ensure_dict_section(&mut cfg, "model")?;
    Ok(cfg)
}

/// Stage the shared selection first, then atomically save all route-specific
/// settings in the host's single configuration write.
struct Staged<'a, H> {
    host: &'a mut H,
    cfg: Value,
}

impl<H: SetupHost> SetupHost for Staged<'_, H> {
    fn load_config(&self) -> Result<Value, String> {
        Ok(self.cfg.clone())
    }
    fn save_config(&mut self, cfg: &Value) -> Result<(), String> {
        self.cfg = cfg.clone();
        Ok(())
    }
    fn deactivate_provider(&mut self) -> Result<(), String> {
        Ok(())
    }
    fn confirm_training(&mut self, warning: &DataTrainingWarning) -> bool {
        self.host.confirm_training(warning)
    }
}

pub(super) fn finish_model(
    host: &mut impl SetupHost,
    selected: &str,
    provider: &str,
    url: Option<&str>,
    mode: Option<&str>,
    finish: impl FnOnce(&mut Value) -> Result<(), String>,
) -> Result<Value, String> {
    let selected = selected.trim();
    if selected.is_empty() || selected.contains("://") || is_known_non_chat_model(selected) {
        return Err("Expected a chat model".into());
    }
    if url.is_some_and(|s| !valid_endpoint(s)) {
        return Err("Invalid endpoint".into());
    }
    let mut cfg = load_config_model_section(host)?;
    let changed = field(&cfg["model"], "default") != selected
        || field(&cfg["model"], "provider") != provider
        || field(&cfg["model"], "base_url") != url.unwrap_or_default();
    let section = cfg["model"].as_object_mut().ok_or("Invalid model")?;
    for key in [
        "api_mode",
        "base_url",
        "auth_mode",
        "entra",
        "extra_headers",
        "key_cmd",
        "headers",
    ] {
        section.remove(key);
    }
    if changed {
        section.remove("context_length");
    }
    let mut stage = Staged { host, cfg };
    persist_model_selection(&mut stage, selected, provider, url, mode)?;
    finish(&mut stage.cfg)?;
    if contains_secrets(&stage.cfg["model"]) {
        return Err("Inline credentials are not allowed".into());
    }
    stage.host.save_config(&stage.cfg)?;
    stage.host.deactivate_provider()?;
    Ok(stage.cfg["model"].take())
}

pub fn models_dev_merged(curated: &[String], catalog: &[String], live_first: bool) -> Vec<String> {
    if catalog.is_empty() {
        return Vec::new();
    }
    let canonical: BTreeMap<_, _> = catalog.iter().map(|id| (id.to_lowercase(), id)).collect();
    let mut seen = BTreeSet::new();
    let (first, second) = if live_first {
        (catalog, curated)
    } else {
        (curated, catalog)
    };
    first
        .iter()
        .chain(second)
        .filter_map(|id| {
            let key = id.to_lowercase();
            seen.insert(key.clone())
                .then(|| canonical.get(&key).copied().unwrap_or(id).clone())
        })
        .collect()
}

pub fn pick_model_or_prompt(models: &[String], input: &str, default: &str) -> Option<String> {
    let input = input.trim();
    let pick = if input.is_empty() { default } else { input };
    if pick.is_empty() {
        return None;
    }
    if !input.is_empty() {
        if let Some(item) = input
            .parse::<usize>()
            .ok()
            .and_then(|n| n.checked_sub(1))
            .and_then(|n| models.get(n))
        {
            return Some(item.clone());
        }
    }
    Some(pick.to_owned())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CredentialChoice {
    UseExisting,
    Reauthenticate,
    Cancel,
}

pub fn prompt_auth_credentials_choice(answer: Option<&str>) -> CredentialChoice {
    match answer.map(str::trim) {
        Some("" | "1") => CredentialChoice::UseExisting,
        Some("2") => CredentialChoice::Reauthenticate,
        _ => CredentialChoice::Cancel,
    }
}

/// Return a local cleanup plan only. Never copy credential material or remove
/// active entries. The credential store applies approved removals separately.
pub fn replaced_credential_ids(
    pools: &Value,
    prefix: &str,
    active: &[String],
) -> BTreeMap<String, Vec<String>> {
    let mut plan = BTreeMap::new();
    if prefix.is_empty() || !active.iter().any(|s| s.trim().starts_with(prefix)) {
        return plan;
    }
    for (key, rows) in pools.as_object().into_iter().flatten() {
        if !key.starts_with(prefix) || active.iter().any(|s| s.trim().eq_ignore_ascii_case(key)) {
            continue;
        }
        let ids: Vec<_> = rows
            .as_array()
            .into_iter()
            .flatten()
            .filter(|r| field(r, "source") == "model_config")
            .map(|r| field(r, "id"))
            .filter(|id| !id.is_empty())
            .map(str::to_owned)
            .collect();
        if !ids.is_empty() {
            plan.insert(key.clone(), ids);
        }
    }
    plan
}

crate::hermes_cli::config::readers! {
    Cfg {
        model,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cfg {
        model,
    }
}

crate::native::inputs::edits! {
    Model {
        pop_base_url remove ["base_url"] => null,
    }
}

crate::native::inputs::assign! {
    Cfg {
        set_model ["model"],
    }
    Model {
        set_api_mode ["api_mode"],
        set_base_url ["base_url"],
        set_provider ["provider"],
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    pub struct Host(pub Value, pub usize);

    impl SetupHost for Host {
        fn load_config(&self) -> Result<Value, String> {
            Ok(self.0.clone())
        }
        fn save_config(&mut self, cfg: &Value) -> Result<(), String> {
            self.0 = cfg.clone();
            self.1 += 1;
            Ok(())
        }
        fn deactivate_provider(&mut self) -> Result<(), String> {
            Ok(())
        }
    }

    #[test]
    fn merge_preserves_curated_order_and_canonical_spelling() {
        assert_eq!(
            models_dev_merged(&["b".into(), "a".into()], &["A".into(), "c".into()], false),
            vec!["b", "A", "c"]
        );
    }

    #[test]
    fn failed_finish_never_commits_partial_config() {
        let mut host = Host(json!({"model":"old"}), 0);
        assert!(
            finish_model(&mut host, "new", "custom", None, None, |_| Err(
                "cancel".into()
            ))
            .is_err()
        );
        assert_eq!(host.1, 0);
        assert_eq!(host.0["model"], "old");
    }
}
