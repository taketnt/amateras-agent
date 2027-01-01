//! Local provider descriptions from explicitly approved plugin extractions.
use super::plugin_host_wire::decode;
use crate::providers::{ProviderProfile, ADOPTED_PROVIDERS};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

pub const CACHE_VERSION: u32 = 2;
pub const EXTRACT_TIMEOUT_SECS: u64 = 60;

pub fn fingerprint(plugin_dir: &Path, runtime: &str) -> io::Result<String> {
    let root = plugin_dir.canonicalize()?;
    if !root.is_dir() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut stack = vec![root.clone()];
    let mut files = BTreeMap::new();
    while let Some(dir) = stack.pop() {
        for item in fs::read_dir(dir)? {
            let item = item?;
            if matches!(item.file_name().to_str(), Some("__pycache__" | ".git")) {
                continue;
            }
            let path = item.path();
            let metadata = path.symlink_metadata()?;
            if metadata.is_dir() {
                stack.push(path);
            } else if metadata.is_file() {
                let relative = path
                    .strip_prefix(&root)
                    .map_err(io::Error::other)?
                    .to_str()
                    .ok_or(io::ErrorKind::InvalidData)?
                    .to_owned();
                let mtime = metadata
                    .modified()?
                    .duration_since(UNIX_EPOCH)
                    .map_err(io::Error::other)?
                    .as_nanos();
                files.insert(relative, (metadata.len(), mtime));
            } else {
                return Err(io::Error::other(
                    "hosted provider contains a link or device",
                ));
            }
        }
    }
    let mut hash = Sha256::new();
    hash.update(format!(
        "{CACHE_VERSION}|{runtime}|{}",
        env!("CARGO_PKG_VERSION")
    ));
    for (path, (size, time)) in files {
        hash.update(format!("{path}|{size}|{time}"));
    }
    Ok(format!("{:x}", hash.finalize()))
}

pub fn cache_file(home: &Path, plugin_dir: &Path) -> io::Result<PathBuf> {
    let root = plugin_dir.canonicalize()?;
    let name = root
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or(io::ErrorKind::InvalidInput)?;
    let key = format!(
        "{:x}",
        Sha256::digest(root.to_str().ok_or(io::ErrorKind::InvalidData)?.as_bytes())
    );
    Ok(home
        .join("cache/plugin_host/model-providers")
        .join(format!("{name}-{}.json", &key[..12])))
}

#[derive(Clone, Default)]
pub struct HostedProfiles {
    pub profiles: Vec<ProviderProfile>,
    pub refused: BTreeMap<String, String>,
}

pub fn load_hosted_profiles(
    payload: &Value,
    approved: &BTreeSet<String>,
) -> Result<HostedProfiles, String> {
    if !payload["error"].is_null() && payload["error"] != "" {
        return Err("provider extraction failed".into());
    }
    let mut out = HostedProfiles::default();
    let mut seen = BTreeSet::new();
    for entry in payload["profiles"]
        .as_array()
        .ok_or("invalid profile list")?
    {
        let name = entry["name"].as_str().ok_or("missing profile name")?;
        if !ADOPTED_PROVIDERS.contains(&name) || !approved.contains(name) {
            continue;
        }
        if !seen.insert(name) {
            return Err("duplicate hosted profile".into());
        }
        if !entry["in_process"].is_null()
            || (!entry["calls"].is_null()
                && !entry["calls"]
                    .as_object()
                    .is_some_and(|calls| calls.is_empty()))
        {
            out.refused.insert(
                name.into(),
                "profile requires a live client or dynamic method".into(),
            );
            continue;
        }
        let fields = entry["fields"]
            .as_object()
            .ok_or("missing provider fields")?;
        if fields.get("name").is_some_and(|v| v != name) {
            return Err("provider identity mismatch".into());
        }
        if fields.get("acp_options").is_some_and(|v| !v.is_null()) {
            out.refused
                .insert(name.into(), "process launch is unavailable".into());
            continue;
        }
        // Copy only inert display, capability and catalog data. Routing configuration
        // and authentication must still be selected independently by the host.
        let mut data = json!({"name":name});
        for key in [
            "display_name",
            "description",
            "api_mode",
            "auth_type",
            "fallback_models",
            "static_models",
            "model_aliases",
            "model_capabilities",
            "supports_streaming",
            "supports_vision",
            "supports_vision_tool_messages",
            "supports_prompt_cache_key",
            "unsupported_response_formats",
        ] {
            if let Some(raw) = fields.get(key) {
                data[key] = decode(raw)?;
            }
        }
        out.profiles.push(ProviderProfile::from_mapping(&data)?);
    }
    Ok(out)
}

/// One in-memory cache per owning home. No pending request survives invalidation.
#[derive(Default)]
pub struct ProfileCache {
    entries: BTreeMap<PathBuf, (String, String, BTreeSet<String>, HostedProfiles)>,
}

impl ProfileCache {
    pub fn forget_hosted_profiles(&mut self, plugin_dir: &Path) {
        self.entries.remove(plugin_dir);
        if let Ok(path) = plugin_dir.canonicalize() {
            self.entries.remove(&path);
        }
    }

    /// Caller supplies an approved, local metadata extractor. No code is imported here.
    pub fn cached_extraction(
        &mut self,
        plugin_dir: &Path,
        module: &str,
        runtime: &str,
        approved: &BTreeSet<String>,
        extract: impl FnOnce(&Path, &str) -> Result<Value, String>,
    ) -> Result<HostedProfiles, String> {
        if approved.is_empty() || module.is_empty() {
            return Err("provider activation denied".into());
        }
        let root = plugin_dir.canonicalize().map_err(|e| e.to_string())?;
        let fingerprint_now = || fingerprint(&root, runtime).map_err(|e| e.to_string());
        let stamp = fingerprint_now()?;
        if let Some((cached, old, scope, profiles)) = self.entries.get(&root) {
            if cached == &stamp && old == module && scope == approved {
                return Ok(profiles.clone());
            }
        }
        let profiles = load_hosted_profiles(&extract(&root, module)?, approved)?;
        if fingerprint_now()? != stamp {
            return Err("plugin changed during extraction".into());
        }
        self.entries.insert(
            root,
            (stamp, module.into(), approved.clone(), profiles.clone()),
        );
        Ok(profiles)
    }
}

crate::native::inputs::fields! {
    Payload {
        error,
        profiles || [],
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        calls || {},
        fields || {},
        type_field ["type"],
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Fields {
        acp_options,
        fixed_temperature,
    }
    Meta {
        async_field ["async"],
        field,
        sig,
    }
}

crate::native::inputs::required! {
    Cached {
        payload,
    }
    Entry {
        name,
    }
    Fields {
        acp_options,
    }
    Payload {
        error,
    }
    Value {
        amount_usd,
        breakdown,
        details,
        fetched_at,
        identity,
        label,
        model_shares,
        notes,
        plan,
        pricing_version,
        provider,
        raw,
        source,
        status,
        title,
        unavailable_reason,
        usage_window,
        windows,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cached {
        fingerprint,
        module_name,
    }
}

crate::native::inputs::assign! {
    Fields {
        set_acp_env ["_acp_env"],
        set_acp_options ["acp_options"],
        set_fixed_temperature ["fixed_temperature"],
    }
}

crate::native::inputs::checks! {
    Fields {
        acp_options_is_not_null ["acp_options"] ne => null,
    }
    Meta {
        has_async ["async"] truthy,
        has_field ["field"] truthy,
    }
    Payload {
        has_error ["error"] truthy,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_unapproved_and_rejects_live_objects() {
        let entries = json!({"profiles":[
            {"name":"anthropic","in_process":"create_client"},
            {"name":"openrouter","fields":{"name":"openrouter","display_name":"OpenRouter"}},
            {"name":"vertex","fields":{}}
        ]});
        let scope = BTreeSet::from(["anthropic".into(), "openrouter".into()]);
        let out = load_hosted_profiles(&entries, &scope).unwrap();
        assert!(out.refused.contains_key("anthropic"));
        assert_eq!(out.profiles.len(), 1);
        assert_eq!(out.profiles[0].name(), "openrouter");
    }
}
