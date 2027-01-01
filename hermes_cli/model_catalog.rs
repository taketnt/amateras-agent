//! Profile-local manifest. A cache miss never initiates a network request.
use super::providers::canonical_provider;
use serde_json::Value;
use std::{
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

pub const SUPPORTED_SCHEMA_VERSION: u64 = 1;
pub const DEFAULT_TTL_MINUTES: u64 = 20;
const MAX_BYTES: u64 = 8 * 1024 * 1024;

pub fn cache_path(home: &Path) -> PathBuf {
    home.join("cache/model_catalog.json")
}

pub fn manifest_written_at(home: &Path) -> f64 {
    fs::symlink_metadata(cache_path(home))
        .ok()
        .filter(|m| m.is_file())
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0.0, |d| d.as_secs_f64())
}

pub fn refresh_interval_seconds(ttl_hours: f64) -> f64 {
    (ttl_hours * 3600.0).max(60.0)
}

pub fn validate_manifest(data: &Value) -> bool {
    data["version"]
        .as_u64()
        .is_some_and(|v| v <= SUPPORTED_SCHEMA_VERSION)
        && data["providers"].as_object().is_some_and(|providers| {
            providers.values().all(|block| {
                block["models"].as_array().is_some_and(|models| {
                    models.iter().all(|m| {
                        m["id"].as_str().is_some_and(|id| {
                            !id.trim().is_empty() && !id.chars().any(char::is_control)
                        })
                    })
                })
            })
        })
}

fn read_local(path: &Path) -> Option<Value> {
    let meta = fs::symlink_metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_BYTES {
        return None;
    }
    let mut text = String::new();
    fs::File::open(path)
        .ok()?
        .take(MAX_BYTES + 1)
        .read_to_string(&mut text)
        .ok()?;
    if text.len() as u64 > MAX_BYTES {
        return None;
    }
    let mut data: Value = serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()?;
    if !validate_manifest(&data) {
        return None;
    }
    data["providers"]
        .as_object_mut()?
        .retain(|k, _| canonical_provider(k) == Some(k.as_str()));
    Some(data)
}

pub fn get_catalog(home: &Path) -> Option<Value> {
    read_local(&cache_path(home))
}

pub fn seed_cache_from_checkout(home: &Path, root: &Path) -> io::Result<bool> {
    for relative in [
        "apps/docs/public/api/model-catalog.json",
        "website/static/api/model-catalog.json",
    ] {
        let Some(body) = read_local(&root.join(relative)) else {
            continue;
        };
        let target = cache_path(home);
        if target.is_symlink() || home.join("cache").is_symlink() {
            return Err(io::Error::other("linked catalog path"));
        }
        crate::utils::files::atomic_json_write(&target, &body)?;
        return Ok(true);
    }
    Ok(false)
}

pub fn block_ids<'a>(catalog: &'a Value, provider: &str) -> Vec<(&'a str, &'a Value)> {
    let Some(key) = canonical_provider(provider) else {
        return Vec::new();
    };
    catalog["providers"][key]["models"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| {
            let id = row["id"].as_str()?.trim();
            (!id.is_empty() && !id.chars().any(char::is_control)).then_some((id, row))
        })
        .collect()
}

pub fn get_curated_openrouter_models(catalog: &Value) -> Vec<(&str, &str)> {
    block_ids(catalog, "openrouter")
        .into_iter()
        .map(|(id, row)| (id, row["description"].as_str().unwrap_or("")))
        .collect()
}

pub fn get_default_model_from_cache<'a>(catalog: &'a Value, provider: &str) -> Option<&'a str> {
    block_ids(catalog, provider)
        .into_iter()
        .find_map(|(id, row)| (row["default"] == true).then_some(id))
}

crate::hermes_cli::config::readers! {
    Cfg {
        model_catalog,
    }
    ProviderCfg {
        url,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    pub struct Changed {
        body: std::collections::BTreeMap<String, serde_json::Value>,
        etag: String,
        url: String,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    pub struct Validator {
        url: String,
        etag: String,
        at: f64,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        providers,
        version,
    }
}

pub const DEFAULT_FETCH_TIMEOUT: f64 = 8.0;
pub const FETCH_RETRY_DELAY_SECONDS: f64 = 300.0;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Raw {
        enabled => true,
        etag,
        providers,
        sha256,
        ttl_hours,
        ttl_minutes,
        url,
    }
}

crate::native::inputs::required! {
    Cfg {
        enabled,
        providers,
        ttl_hours,
        url,
    }
    Raw {
        at,
        etag,
        ttl_hours,
        url,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cfg {
        model_catalog,
    }
    Pblock {
        models,
    }
    ProviderCfg {
        url,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reject_future_schema_and_blank_ids() {
        assert!(!validate_manifest(&json!({"version":2,"providers":{}})));
        assert!(!validate_manifest(
            &json!({"version":1,"providers":{"custom":{"models":[{"id":"  "}]}}})
        ));
        assert_eq!(refresh_interval_seconds(0.0), 60.0);
    }

    #[test]
    fn defaults_are_scoped_to_approved_providers() {
        let m = json!({"version":1,"providers":{"openrouter":{"models":[{"id":" a ","default":true}]},
            "unknown":{"models":[{"id":"b","default":true}]}}});
        assert!(validate_manifest(&m));
        assert_eq!(get_default_model_from_cache(&m, "or"), Some("a"));
        assert_eq!(get_default_model_from_cache(&m, "unknown"), None);
        assert_eq!(get_curated_openrouter_models(&m), vec![("a", "")]);
    }
}
