//! Durable profile-scoped plugin JSON and guarded relative settings.
use super::plugins_manifest::portable_data_namespace;
use crate::utils::files::{atomic_json_write_with, WriteOptions};
use serde_json::{json, Value};
use std::{
    fs, io,
    path::{Path, PathBuf},
};

pub const QUOTA_BYTES: usize = 10 * 1024 * 1024;

fn simple(key: &str, max: usize, allowed: &[u8]) -> bool {
    key.len() <= max
        && key.starts_with(|c: char| c.is_ascii_alphanumeric())
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || allowed.contains(&b))
}

pub fn plugin_relative_segments(key: &str) -> io::Result<Vec<&str>> {
    let parts: Vec<_> = key.split('.').collect();
    if matches!(
        parts[0].to_ascii_lowercase().as_str(),
        "model" | "plugins" | "security" | "settings"
    ) || !parts.iter().all(|s| simple(s, 128, b"_-"))
    {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    Ok(parts)
}

pub fn nested_plugin_value<'a>(mut v: &'a Value, segments: &[&str]) -> Option<&'a Value> {
    for key in segments {
        v = v.get(*key)?;
    }
    Some(v)
}

/// save must enforce effective administrator policy and merge under the config lock.
pub fn save_plugin_setting(
    plugin: &str,
    key: &str,
    value: Value,
    managed: bool,
    is_managed: impl FnOnce(&str) -> bool,
    save: impl FnOnce(&[&str], Value) -> io::Result<()>,
) -> io::Result<()> {
    if managed
        || plugin.is_empty()
        || plugin
            .split('/')
            .any(|s| !simple(s, 128, b"_.-") || s.contains(".."))
    {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let mut path = vec!["plugins", "entries", plugin, "settings"];
    path.extend(plugin_relative_segments(key)?);
    if is_managed(&path.join(".")) {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let nested = path.iter().rev().fold(value, |v, s| json!({(*s):v}));
    save(&path, nested)
}

fn sdk_name(key: &str) -> bool {
    let stem = key.split('.').next().unwrap_or_default();
    let device = matches!(stem, "con" | "prn" | "aux" | "nul")
        || ["com", "lpt"].iter().any(|p| {
            stem.strip_prefix(*p)
                .is_some_and(|s| s.len() == 1 && matches!(s.as_bytes()[0], b'1'..=b'9'))
        });
    !device
        && !key.starts_with("agent-plugin-")
        && !key.contains("..")
        && !key.ends_with('.')
        && simple(key, 64, b"._-")
        && key == key.to_ascii_lowercase()
}

/// Acquire a host-approved exclusive OS lock until the returned guard drops.
pub trait StateLocks {
    type Guard;
    fn lock(&self, path: &Path) -> io::Result<Self::Guard>;
}

pub struct PluginState {
    home: PathBuf,
    namespace: String,
    sdk: String,
}

impl PluginState {
    pub fn new(home: &Path, plugin: &str, data_namespace: &str) -> io::Result<Self> {
        if plugin.trim().is_empty() {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let namespace = if data_namespace.is_empty() {
            portable_data_namespace(plugin)
        } else if data_namespace.starts_with("agent-plugin-") && simple(data_namespace, 192, b"_-")
        {
            data_namespace.to_string()
        } else {
            portable_data_namespace(data_namespace)
        };
        let sdk = if data_namespace.is_empty() && sdk_name(plugin) {
            plugin.into()
        } else {
            namespace.clone()
        };
        Ok(Self {
            home: home.canonicalize()?,
            namespace,
            sdk,
        })
    }

    pub fn profile_home(&self) -> &Path {
        &self.home
    }
    pub fn data_dir(&self) -> PathBuf {
        self.home.join("plugin-data").join(&self.namespace)
    }
    pub fn sdk_data_dir(&self) -> PathBuf {
        self.home.join("plugin-data").join(&self.sdk)
    }
    pub fn path(&self) -> PathBuf {
        self.data_dir().join("state.json")
    }
    pub fn quota_bytes(&self) -> usize {
        QUOTA_BYTES
    }

    fn locked<L: StateLocks>(&self, locks: &L, key: &str) -> io::Result<(L::Guard, Value)> {
        if !simple(key, 128, b"_.:-") || key.contains("..") {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let dir = self.data_dir();
        let lock = dir.join(".state.json.lock");
        if self.home.is_symlink()
            || self.home.join("plugin-data").is_symlink()
            || dir.is_symlink()
            || lock.is_symlink()
            || self.path().is_symlink()
        {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let guard = locks.lock(&lock)?;
        if dir.canonicalize()? != dir || self.path().is_symlink() {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let data: Value = match fs::read_to_string(self.path()) {
            Ok(s) => serde_json::from_str(s.trim_start_matches('\u{feff}'))?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => json!({}),
            Err(e) => return Err(e),
        };
        if !data.is_object() {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok((guard, data))
    }

    pub fn get(&self, locks: &impl StateLocks, key: &str, default: Value) -> io::Result<Value> {
        let (_lease, data) = self.locked(locks, key)?;
        Ok(data.get(key).cloned().unwrap_or(default))
    }

    fn write(&self, data: &Value) -> io::Result<()> {
        atomic_json_write_with(
            &self.path(),
            data,
            &WriteOptions {
                mode: Some(0o600),
                create_mode: Some(0o600),
                ..Default::default()
            },
            false,
            true,
        )
    }

    pub fn set(&self, locks: &impl StateLocks, key: &str, value: Value) -> io::Result<()> {
        let (_lease, mut data) = self.locked(locks, key)?;
        data[key] = value;
        if serde_json::to_vec_pretty(&data)?.len() > QUOTA_BYTES {
            return Err(io::Error::other("plugin state quota exceeded"));
        }
        self.write(&data)
    }

    pub fn delete(&self, locks: &impl StateLocks, key: &str) -> io::Result<()> {
        let (_lease, mut data) = self.locked(locks, key)?;
        if data.as_object_mut().and_then(|m| m.remove(key)).is_some() {
            self.write(&data)?;
        }
        Ok(())
    }
}

crate::native::patterns::compiled!(
    PLUGIN_SETTING_SEGMENT_PATTERN,
    r#"\A(?:^[A-Za-z0-9][A-Za-z0-9_-]{0,127}$)\z"#
);

crate::native::patterns::compiled!(
    PLUGIN_STATE_KEY_PATTERN,
    r#"\A(?:^[A-Za-z0-9][A-Za-z0-9_.:-]{0,127}$)\z"#
);

pub const PLUGIN_STATE_QUOTA_BYTES: usize = 10 * 1024 * 1024;

#[cfg(test)]
mod tests {
    use super::*;

    struct Local;
    impl StateLocks for Local {
        type Guard = ();
        fn lock(&self, path: &Path) -> io::Result<()> {
            fs::create_dir_all(path.parent().unwrap())
        }
    }

    #[test]
    fn isolated_roundtrip() {
        let root =
            std::env::temp_dir().join(format!("amateras-plugin-state-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let p = PluginState::new(&root, "one", "").unwrap();
        let other = PluginState::new(&root, "two", "").unwrap();
        p.set(&Local, "item:one", json!(1)).unwrap();
        assert_eq!(p.get(&Local, "item:one", Value::Null).unwrap(), 1);
        assert!(other
            .get(&Local, "item:one", Value::Null)
            .unwrap()
            .is_null());
        p.delete(&Local, "item:one").unwrap();
        assert!(p.get(&Local, "item:one", Value::Null).unwrap().is_null());
        assert!(p.set(&Local, "x..y", Value::Null).is_err());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn managed_or_global_keys_cannot_escape() {
        assert!(plugin_relative_segments("Model.url").is_err());
        assert!(save_plugin_setting(
            "p",
            "retry.policy",
            Value::Null,
            false,
            |_| true,
            |_, _| panic!()
        )
        .is_err());
        assert!(!sdk_name("com1.txt"));
    }
}
