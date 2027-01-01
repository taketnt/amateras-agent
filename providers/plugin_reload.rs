//! Explicitly requested, transactional replacement of provider declarations.
//! Snapshot metadata is read only from the requested directory. No source
//! files are imported or executed. Failed refreshes retain the last good layer.
use super::{
    __init__::{Registry, ADOPTED_PROVIDERS},
    base::ProviderProfile,
};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{self, Read},
    path::Path,
};

fn scan(root: &Path, dir: &Path, hash: &mut Sha256) -> io::Result<()> {
    let mut entries = fs::read_dir(dir)?.collect::<Result<Vec<_>, _>>()?;
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let path = entry.path();
        let name = entry.file_name();
        let name = name.to_str().ok_or(io::ErrorKind::InvalidData)?;
        let kind = entry.file_type()?;
        if kind.is_symlink() {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        if kind.is_dir() {
            if !matches!(
                name,
                "__pycache__" | ".git" | "node_modules" | "tests" | "evals" | ".venv" | "target"
            ) {
                scan(root, &path, hash)?;
            }
            continue;
        }
        if !kind.is_file()
            || !(name.ends_with(".rs")
                || matches!(name, "plugin.yaml" | "plugin.yml" | "plugin.json"))
        {
            continue;
        }
        let relative = path
            .strip_prefix(root)
            .map_err(|_| io::ErrorKind::InvalidInput)?
            .to_str()
            .ok_or(io::ErrorKind::InvalidData)?
            .replace('\\', "/");
        let mut file = fs::File::open(&path)?;
        let size = file.metadata()?.len();
        hash.update((relative.len() as u64).to_be_bytes());
        hash.update(relative.as_bytes());
        hash.update(size.to_be_bytes());
        let mut buf = [0u8; 8192];
        let mut count = 0;
        loop {
            let read = file.read(&mut buf)?;
            if read == 0 {
                break;
            }
            hash.update(&buf[..read]);
            count += read as u64;
        }
        if count != size {
            return Err(io::ErrorKind::InvalidData.into());
        }
    }
    Ok(())
}
pub fn tree_fingerprint(root: &Path) -> io::Result<String> {
    if !fs::symlink_metadata(root)?.is_dir() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut hash = Sha256::new();
    scan(root, root, &mut hash)?;
    Ok(format!("{:x}", hash.finalize()))
}
#[derive(Default, Clone)]
pub struct PluginLists {
    pub enabled: Option<BTreeSet<String>>,
    pub disabled: BTreeSet<String>,
    pub recalled: BTreeSet<String>,
}
impl PluginLists {
    pub fn allows(&self, name: &str, manifest: &str) -> bool {
        let qualified = format!("model-providers/{name}");
        let keys = [name, manifest, qualified.as_str()];
        ADOPTED_PROVIDERS.contains(&name)
            && !keys
                .iter()
                .any(|&k| self.disabled.contains(k) || self.recalled.contains(k))
            && self
                .enabled
                .as_ref()
                .is_none_or(|s| keys.iter().any(|&k| s.contains(k)))
    }
}
#[derive(Clone)]
struct Publication {
    name: String,
    fingerprint: String,
    profile: ProviderProfile,
}
pub struct ReloadState {
    registry: Registry,
    publications: Vec<Publication>,
    errors: BTreeMap<String, String>,
}
impl ReloadState {
    /// One instance per profile home. Discarding it drops the private layer.
    pub fn new(registry: Registry) -> Self {
        Self {
            registry,
            publications: vec![],
            errors: BTreeMap::new(),
        }
    }
    pub fn registry(&self) -> &Registry {
        &self.registry
    }
    pub fn plugin_load_errors(&self) -> &BTreeMap<String, String> {
        &self.errors
    }
    pub fn plugin_load_error(&self, name: &str) -> Option<&str> {
        self.errors.get(name).map(String::as_str)
    }
    fn publish(&mut self, next: Vec<Publication>) -> Result<(), String> {
        self.registry
            .replace_local(next.iter().map(|e| e.profile.clone()))?;
        self.publications = next;
        Ok(())
    }
    pub fn withdraw(&mut self, name: &str) -> Result<bool, String> {
        let mut next = self.publications.clone();
        next.retain(|e| e.name != name);
        let changed = next.len() != self.publications.len();
        if changed {
            self.publish(next)?
        }
        self.errors.remove(name);
        Ok(changed)
    }
    pub fn forget_home(&mut self) -> Result<(), String> {
        if !self.publications.is_empty() {
            self.publish(Vec::new())?
        }
        self.registry.set_named_custom(Vec::new());
        self.errors.clear();
        Ok(())
    }
    /// The host explicitly supplies an already validated, compiled declaration.
    /// A disabled or recalled package is withdrawn before any filesystem access.
    pub fn import_into_layer(
        &mut self,
        dir: &Path,
        manifest: &str,
        gates: &PluginLists,
        profile: ProviderProfile,
    ) -> Result<bool, String> {
        let name = profile.name().to_owned();
        if !gates.allows(&name, manifest) {
            return self.withdraw(&name);
        }
        let result = (|| -> Result<bool, String> {
            if dir.file_name().and_then(|s| s.to_str()) != Some(name.as_str()) {
                return Err("provider directory mismatch".into());
            }
            let fingerprint = tree_fingerprint(dir).map_err(|_| "unreadable provider snapshot")?;
            let mut next = self.publications.clone();
            if let Some(old) = next.iter_mut().find(|e| e.name == name) {
                if old.fingerprint == fingerprint && old.profile == profile {
                    return Ok(false);
                }
                old.profile = profile;
                old.fingerprint = fingerprint;
            } else {
                next.push(Publication {
                    name: name.clone(),
                    fingerprint,
                    profile,
                })
            }
            self.publish(next)?;
            Ok(true)
        })();
        match &result {
            Ok(_) => {
                self.errors.remove(&name);
            }
            Err(error) => {
                self.errors.insert(name, error.clone());
            }
        }
        result
    }
}

pub const SETUP_WAIT_SECONDS: usize = 30;
pub const IMPORT_WAIT_SECONDS: f64 = 10.0;
