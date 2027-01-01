//! Local catalog evidence only. These guards never switch a provider or fetch a catalog.
use super::models_profile_cache::ProfileCache;
use crate::providers::{base::catalog_ids, Registry, ADOPTED_PROVIDERS};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Default)]
pub struct CredentialStatus {
    pub openrouter_key_configured: bool,
    pub logged_in: bool,
    pub configured: bool,
    pub has_credentials: bool,
    pub has_available: bool,
}

/// Only pass custom targets explicitly configured in this profile.
pub fn provider_has_credentials(
    provider: &str,
    inspect: impl FnOnce(&str) -> Option<CredentialStatus>,
) -> bool {
    let id = provider.trim().to_ascii_lowercase();
    if id == "custom"
        || id
            .strip_prefix("custom:")
            .is_some_and(|s| !s.trim().is_empty())
    {
        return true;
    }
    if !ADOPTED_PROVIDERS.contains(&id.as_str()) {
        return false;
    }
    inspect(&id).is_some_and(|s| {
        (id == "openrouter" && s.openrouter_key_configured)
            || s.logged_in
            || s.configured
            || (s.has_credentials && s.has_available)
    })
}

fn vendor(model: &str) -> Option<String> {
    let name = model
        .trim_matches(super::input_sanitize::whitespace)
        .to_lowercase();
    if let Some((prefix, _)) = name.split_once('/') {
        return (!prefix.is_empty()).then(|| prefix.to_owned());
    }
    [
        ("claude", "anthropic"),
        ("gpt", "openai"),
        ("o1", "openai"),
        ("o3", "openai"),
        ("o4", "openai"),
        ("gemini", "google"),
        ("gemma", "google"),
    ]
    .into_iter()
    .find_map(|(prefix, owner)| name.starts_with(prefix).then(|| owner.to_owned()))
}

pub fn catalog_match(model: &str, ids: &[String]) -> Option<String> {
    let wanted = model
        .trim_matches(super::input_sanitize::whitespace)
        .to_lowercase();
    if wanted.is_empty() {
        return None;
    }
    ids.iter()
        .find(|id| id.to_lowercase() == wanted)
        .or_else(|| {
            ids.iter().find(|id| {
                id.split_once('/')
                    .is_some_and(|(_, bare)| bare.to_lowercase() == wanted)
            })
        })
        .cloned()
}

#[derive(Default)]
pub struct Catalogs {
    pub cached: ProfileCache<Value>,
    pub curated: BTreeMap<String, Vec<String>>,
    pub relisted: BTreeMap<String, BTreeSet<String>>,
}

fn normalize(registry: &Registry, provider: &str) -> Option<String> {
    let name = provider.trim().to_ascii_lowercase();
    let canonical = match name.as_str() {
        "" | "auto" | "custom" | "openrouter" => return None,
        "claude" | "claude-code" => "anthropic",
        "google-vertex" | "vertex-ai" | "gcp-vertex" | "vertexai" => "vertex",
        "aws" | "aws-bedrock" | "amazon-bedrock" | "amazon" => "bedrock",
        "chatgpt" | "chatgpt-codex" => "openai-codex",
        raw => registry.get_provider_profile(raw).map_or(raw, |p| p.name()),
    };
    (ADOPTED_PROVIDERS.contains(&canonical) && !matches!(canonical, "custom" | "openrouter"))
        .then(|| canonical.to_owned())
}

impl Catalogs {
    pub fn current_provider_catalog_match(
        &self,
        registry: &Registry,
        model: &str,
        current: &str,
    ) -> Option<String> {
        let id = normalize(registry, current)?;
        let cached = self
            .cached
            .profile_slot_get(Some(registry), &id, Value::Null);
        catalog_match(model, &catalog_ids(&cached)?)
    }

    pub fn owned_models(&self, registry: &Registry, provider: &str) -> Vec<String> {
        let mut ids = self.curated.get(provider).cloned().unwrap_or_else(|| {
            registry
                .get_provider_profile(provider)
                .map(|p| p.strings("static_models").map(str::to_owned).collect())
                .unwrap_or_default()
        });
        if let Some(relisted) = self.relisted.get(provider) {
            ids.retain(|id| !relisted.contains(&id.to_lowercase()));
        }
        ids
    }

    pub fn native_vendor(&self, registry: &Registry, provider: &str) -> Option<String> {
        let id = normalize(registry, provider)?;
        if registry
            .get_provider_profile(&id)
            .is_some_and(|p| p.as_mapping()["aggregator"] == true)
        {
            return None;
        }
        let owned = self.owned_models(registry, &id);
        let owner = vendor(owned.first()?)?;
        owned
            .iter()
            .skip(1)
            .all(|model| vendor(model).as_ref() == Some(&owner))
            .then_some(owner)
    }

    pub fn current_provider_owns_vendor(
        &self,
        registry: &Registry,
        model: &str,
        provider: &str,
    ) -> bool {
        vendor(model).is_some_and(|v| self.native_vendor(registry, provider).as_ref() == Some(&v))
    }

    pub fn native_first(
        &self,
        registry: &Registry,
        providers: &[String],
        model: &str,
    ) -> Vec<String> {
        let mut ordered = providers.to_owned();
        if let Some(owner) = vendor(model) {
            ordered.sort_by_key(|id| self.native_vendor(registry, id).as_ref() != Some(&owner));
        }
        ordered
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Status {
        configured,
        logged_in,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Status {
        logged_in_or_configured ["logged_in", "configured"],
    }
}

crate::native::inputs::checks! {
    Status {
        has_configured ["configured"] truthy,
        has_logged_in ["logged_in"] truthy,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn unicode_exact_before_vendor_match() {
        let ids = ["vendor/Écho".into(), "ÉCHO".into()];
        assert_eq!(catalog_match("\u{1f}écho ", &ids).as_deref(), Some("ÉCHO"));
        assert_eq!(
            catalog_match("écho", &ids[..1]).as_deref(),
            Some("vendor/Écho")
        );
    }

    #[test]
    fn exact_spelling_beats_bare_match_and_uses_only_current_home() {
        let registry = Registry::for_home("one", false);
        let other = Registry::for_home("two", false);
        let catalogs = Catalogs::default();
        catalogs.cached.profile_slot_set(
            Some(&registry),
            "openai-codex",
            json!(["openai/gpt-test", "GPT-test"]),
        );
        let resolve = |r| catalogs.current_provider_catalog_match(r, "gpt-test", "chatgpt");
        assert_eq!(resolve(&registry).as_deref(), Some("GPT-test"));
        assert_eq!(resolve(&other), None);
    }

    #[test]
    fn ambiguous_catalog_has_no_native_vendor() {
        let registry = Registry::new();
        let mut catalogs = Catalogs::default();
        catalogs
            .curated
            .insert("anthropic".into(), vec!["claude-x".into(), "other".into()]);
        assert_eq!(catalogs.native_vendor(&registry, "anthropic"), None);
        catalogs
            .relisted
            .insert("anthropic".into(), BTreeSet::from(["other".into()]));
        let order = ["openrouter".into(), "anthropic".into(), "custom".into()];
        assert_eq!(
            catalogs.native_first(&registry, &order, "claude-new"),
            ["anthropic", "openrouter", "custom"]
        );
        assert!(!provider_has_credentials("openrouter", |_| None));
        assert!(provider_has_credentials("custom:house", |_| panic!()));
    }
}
