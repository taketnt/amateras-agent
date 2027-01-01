use super::{
    endpoint::{managed_get_json, Endpoint, RuntimeHost, LLAMACPP_ALIASES},
    growth::is_managed_endpoint,
};
use std::collections::BTreeMap;
pub const ACCEPTED_IMAGE_MIMES: &[&str] = &["image/png", "image/jpeg"];
pub fn is_managed_provider(provider: &str, base_url: &str, state: Option<&Endpoint>) -> bool {
    let p = provider.trim().to_lowercase();
    LLAMACPP_ALIASES.contains(&p.as_str()) || p == "custom" && is_managed_endpoint(base_url, state)
}
#[derive(Default, Clone)]
pub struct CatalogEntry {
    pub reasoning_efforts: Vec<String>,
    pub reasoning_effort_overrides: BTreeMap<String, String>,
    pub mmproj: Option<String>,
}
pub trait Catalog {
    fn entry_for_model(&self, id: &str) -> Option<CatalogEntry>;
    fn staged(&self, id: &str) -> bool;
    fn asset_exists(&self, name: &str) -> bool;
    fn sideload_has_mmproj(&self, id: &str) -> bool;
}
fn managed_entry(
    catalog: &impl Catalog,
    provider: &str,
    base_url: &str,
    id: &str,
    state: Option<&Endpoint>,
) -> Option<CatalogEntry> {
    if id.is_empty() || !is_managed_provider(provider, base_url, state) {
        return None;
    }
    catalog.entry_for_model(id)
}
pub fn managed_reasoning_efforts(
    catalog: &impl Catalog,
    provider: &str,
    base_url: &str,
    id: &str,
    state: Option<&Endpoint>,
) -> Option<Vec<String>> {
    managed_entry(catalog, provider, base_url, id, state)
        .map(|e| e.reasoning_efforts)
        .filter(|v| !v.is_empty())
}
pub fn managed_reasoning_effort_overrides(
    catalog: &impl Catalog,
    provider: &str,
    base_url: &str,
    id: &str,
    state: Option<&Endpoint>,
) -> Option<BTreeMap<String, String>> {
    managed_entry(catalog, provider, base_url, id, state)
        .map(|e| e.reasoning_effort_overrides)
        .filter(|v| !v.is_empty())
}
pub fn managed_model_supports_vision(
    catalog: &impl Catalog,
    host: &mut impl RuntimeHost,
    id: &str,
) -> Option<bool> {
    if id.is_empty() || !catalog.staged(id) {
        return None;
    }
    if let Some(props) = managed_get_json(host, "/props", id, 3) {
        if let Some(v) = props["modalities"]["vision"].as_bool() {
            return Some(v);
        }
    }
    match catalog.entry_for_model(id) {
        Some(e) => Some(e.mmproj.is_some_and(|name| catalog.asset_exists(&name))),
        None => catalog.sideload_has_mmproj(id).then_some(true),
    }
}
crate::native::inputs::required! {
    Modalities {
        vision,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Modalities {
        vision ["vision"],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn aliases_do_not_make_arbitrary_custom_urls_managed() {
        assert!(is_managed_provider(" LLama.CPP ", "", None));
        assert!(!is_managed_provider(
            "custom",
            "http://127.0.0.1:8080/v1",
            None
        ));
        assert!(!is_managed_provider("other", "", None));
    }
}
