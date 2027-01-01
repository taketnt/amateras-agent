//! Model facts from the explicitly populated runtime registry.
pub use crate::providers::model::{
    call_usage, request_context, AcpOptions, ApiEndpoint, ExternalProcess, ModelProvider,
    RequestContext,
};
use crate::providers::{base::catalog_ids, Registry};
pub use crate::tools::schema_sanitizer::{normalize_type_array, strip_nullable_unions};
use std::collections::BTreeSet;

#[derive(Clone, Default, Debug)]
pub struct ModelRoute {
    pub provider: String,
    pub model: String,
    pub base_url: String,
}
#[derive(Clone, Default, Debug)]
pub struct ProviderRow {
    pub id: String,
    pub label: String,
    pub custom: bool,
    pub base_url: String,
    pub sign_in: bool,
    pub model_count: usize,
}
#[derive(Clone, Default, Debug)]
pub struct UsageWindow {
    pub label: String,
    pub used_percent: Option<f64>,
    pub reset_at: Option<f64>,
    pub detail: String,
    pub model_scope: bool,
}
#[derive(Clone, Default, Debug)]
pub struct AccountUsage {
    pub provider: String,
    pub title: String,
    pub fetched_at: f64,
    pub plan: String,
    pub windows: Vec<UsageWindow>,
    pub details: Vec<String>,
    pub unavailable_reason: String,
    pub model_shares: Vec<(String, f64)>,
}
pub const REASONING_EFFORTS: [&str; 9] = [
    "none",
    "minimal",
    "low",
    "medium",
    "high",
    "xhigh",
    "max",
    "ultra",
    "persistent",
];
pub struct ModelFacts<'a> {
    pub registry: &'a Registry,
    pub route: ModelRoute,
    pub usage: &'a [AccountUsage],
}
impl ModelFacts<'_> {
    pub fn known(&self, name: &str) -> bool {
        self.registry.get_provider_profile(name).is_some()
    }
    pub fn normalize_provider(&self, name: &str) -> String {
        self.registry
            .get_provider_profile(name)
            .map(|p| p.name().into())
            .unwrap_or_else(|| name.trim().to_ascii_lowercase())
    }
    pub fn models(&self, name: &str) -> Vec<String> {
        let Some(p) = self.registry.get_provider_profile(name) else {
            return vec![];
        };
        let mut seen = BTreeSet::new();
        let mut models = catalog_ids(&p.as_mapping()["static_models"]).unwrap_or_default();
        models.extend(p.strings("fallback_models").map(str::to_owned));
        if self.normalize_provider(&self.route.provider) == p.name() {
            models.push(self.route.model.clone());
        }
        models.retain(|s| !s.is_empty() && seen.insert(s.clone()));
        models
    }
    pub fn providers(&self) -> Vec<ProviderRow> {
        self.registry
            .list_providers()
            .into_iter()
            .map(|p| {
                let m = p.as_mapping();
                let label = m["display_name"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .unwrap_or(p.name());
                ProviderRow {
                    id: p.name().into(),
                    label: label.into(),
                    custom: p.name() == "custom",
                    base_url: m["base_url"]
                        .as_str()
                        .and_then(super::projection::local_model_url)
                        .unwrap_or_default(),
                    sign_in: m["auth_type"] == "oauth",
                    model_count: self.models(p.name()).len(),
                }
            })
            .collect()
    }
    fn values(&self, name: &str, model: &str, key: &str) -> Vec<String> {
        let Some(p) = self.registry.get_provider_profile(name) else {
            return vec![];
        };
        p.as_mapping()["model_capabilities"][model][key]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| v.as_str().map(str::to_owned))
            .collect()
    }
    pub fn efforts(&self, name: &str, model: &str) -> Vec<String> {
        self.values(name, model, "efforts")
            .into_iter()
            .filter(|s| REASONING_EFFORTS.contains(&s.as_str()))
            .collect()
    }
    pub fn service_tier(&self, name: &str, model: &str, tier: &str) -> Option<String> {
        self.values(name, model, "service_tiers")
            .into_iter()
            .find(|s| s == tier)
    }
    pub fn account_usage(&self, name: &str) -> Option<&AccountUsage> {
        let id = self.normalize_provider(name);
        self.usage.iter().find(|u| u.provider == id)
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    ProviderRow {
        id,
        label,
        custom => false,
        base_url => "",
        sign_in => false,
        model_count => 0,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    ModelRoute {
        provider,
        model,
        base_url => "",
    }
}
