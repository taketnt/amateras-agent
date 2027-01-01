//! Profile-owned model services. This module never reads a credential or inherits the process environment.
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};
pub const CLI_LOGIN_DIRS: &str = "cli-logins";
#[derive(Clone)]
pub struct ModelManifest {
    pub key: String,
    pub declared_env: BTreeSet<String>,
}
fn safe_name(s: &str) -> bool {
    !s.is_empty()
        && s != "."
        && s != ".."
        && !s.contains(['/', '\\', ':', '\0'])
        && !s.chars().any(char::is_control)
}
pub fn model_manifest(
    directory: &Path,
    installed: Option<&Path>,
    companions: &[String],
    load: impl FnOnce(&Path) -> Result<Value, &'static str>,
) -> Result<ModelManifest, &'static str> {
    let parent = installed
        .unwrap_or(directory)
        .parent()
        .ok_or("missing model owner")?;
    let leaf = directory
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or("invalid provider directory")?;
    let v = load(&super::manifest::manifest(directory)?)?;
    if v["kind"] != "model-provider" {
        return Err("expected model-provider manifest");
    }
    let name = v["name"].as_str().unwrap_or(leaf);
    if !safe_name(name) {
        return Err("invalid model provider name");
    }
    let key = if companions.iter().any(|s| s == leaf) {
        let owner = parent
            .file_name()
            .and_then(|v| v.to_str())
            .filter(|s| safe_name(s))
            .ok_or("missing owner")?;
        format!("{owner}/{name}")
    } else {
        name.into()
    };
    let mut declared_env = BTreeSet::new();
    for field in ["requires_env", "optional_env"] {
        for entry in v[field].as_array().into_iter().flatten() {
            let n = entry
                .as_str()
                .or_else(|| entry["name"].as_str())
                .ok_or("invalid environment declaration")?;
            if n.is_empty()
                || n.as_bytes()[0].is_ascii_digit()
                || !n.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            {
                return Err("invalid environment name");
            }
            declared_env.insert(n.into());
        }
    }
    Ok(ModelManifest { key, declared_env })
}
pub fn namespace(key: &str) -> String {
    if safe_name(key)
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        && !key.starts_with("agent-plugin-")
    {
        return key.into();
    }
    let slug: String = key
        .to_lowercase()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '-'
            }
        })
        .collect();
    let slug = slug.trim_matches(['-', '_']);
    let digest = format!("{:x}", Sha256::digest(key.as_bytes()));
    format!(
        "agent-plugin-{}-{}",
        if slug.is_empty() { "plugin" } else { slug },
        &digest[..8]
    )
}
pub struct ModelSecrets<'a> {
    pub manifest: &'a ModelManifest,
    pub home: &'a Path,
}
impl ModelSecrets<'_> {
    pub fn declared(&self, name: &str) -> bool {
        self.manifest.declared_env.contains(name)
    }
    pub fn location(&self) -> PathBuf {
        self.home.join(".env")
    }
}
pub trait ModelHost {
    fn login_dir(&self) -> Result<PathBuf, &'static str>;
    fn cli_prefix(&self) -> Result<String, &'static str>;
    fn owner_setting(&self, key: &str) -> Result<Vec<Value>, &'static str>;
    fn process_env(&self, keep: &[String]) -> Result<BTreeMap<String, String>, &'static str>;
}
pub fn owner_setting(
    package: &str,
    key: &str,
    configs: &[(PathBuf, Value)],
) -> Result<Vec<Value>, &'static str> {
    if key.split('.').any(str::is_empty) {
        return Err("invalid owner setting");
    }
    let mut homes = BTreeSet::new();
    let mut result = vec![];
    for (home, config) in configs {
        if !homes.insert(home) {
            continue;
        }
        if !config.is_object() {
            return Err("owner configuration unavailable");
        }
        let mut v = Some(&config["plugins"]["entries"][package]["settings"]);
        for k in key.split('.') {
            v = v.and_then(|o| o.get(k));
        }
        if let Some(v) = v {
            if crate::tools::mcp::transport::sensitive_arguments(&serde_json::json!({(key):v})) {
                return Err("sensitive setting refused");
            }
            result.push(v.clone());
        }
    }
    Ok(result)
}
const RUNTIME: &[&str] = &[
    "PATH",
    "HOME",
    "AMATERAS_HOME",
    "LANG",
    "LC_ALL",
    "TMPDIR",
    "TMP",
    "TEMP",
    "TERM",
    "USERPROFILE",
    "SYSTEMROOT",
    "SystemRoot",
    "APPDATA",
    "LOCALAPPDATA",
    "PATHEXT",
    "COMSPEC",
];
pub fn process_env(
    keep: &[String],
    manifest: Option<&ModelManifest>,
    public: &BTreeMap<String, String>,
) -> Result<BTreeMap<String, String>, &'static str> {
    let mut result = BTreeMap::new();
    for name in keep {
        if !manifest.is_some_and(|m| m.declared_env.contains(name)) {
            return Err("undeclared environment name");
        }
        if !RUNTIME.contains(&name.as_str()) {
            return Err("custom process environment disabled");
        }
    }
    for &k in RUNTIME {
        if let Some(v) = public.get(k).filter(|v| !v.contains('\0')) {
            result.insert(k.into(), v.clone());
        }
    }
    Ok(result)
}
pub struct ProfileModelHost<'a> {
    pub manifest: &'a ModelManifest,
    pub home: &'a Path,
    pub profile_selector: &'a str,
    pub public_owner_configs: &'a [(PathBuf, Value)],
    pub public_runtime: &'a BTreeMap<String, String>,
}
impl ModelHost for ProfileModelHost<'_> {
    fn login_dir(&self) -> Result<PathBuf, &'static str> {
        Ok(self
            .home
            .join(CLI_LOGIN_DIRS)
            .join(namespace(&self.manifest.key)))
    }
    fn cli_prefix(&self) -> Result<String, &'static str> {
        Ok(format!("amateras {}", self.profile_selector)
            .trim_end()
            .into())
    }
    fn owner_setting(&self, k: &str) -> Result<Vec<Value>, &'static str> {
        owner_setting(&self.manifest.key, k, self.public_owner_configs)
    }
    fn process_env(&self, keep: &[String]) -> Result<BTreeMap<String, String>, &'static str> {
        process_env(keep, Some(self.manifest), self.public_runtime)
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        settings,
    }
}
