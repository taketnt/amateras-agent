//! Local profile configuration with owner-scoped last-known-good recovery.
use super::{
    config_backups::{backup_config, load_newest_good_backup, DEFAULT_KEEP},
    config_env_refs::{expand_recorded, EnvRefs, Snapshot},
    config_model_section::normalize_root_model_keys,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Default)]
pub struct ReadOptions<'a> {
    pub fail_closed: bool,
    pub ignore_user: bool,
    pub worker_snapshot: Option<&'a Value>,
    pub managed: Option<&'a Value>,
    pub allow_disk_backup: bool,
    pub skip_cache_write: bool,
}

struct Cached {
    digest: [u8; 32],
    raw: Value,
    overlay: Value,
    env: Snapshot,
    value: Value,
}

/// Allocate one instance per profile owner and drop it on profile retirement.
/// Callers hold the profile configuration lock across a read and any backup.
pub struct EffectiveConfig {
    path: PathBuf,
    cache: Option<Cached>,
    recovered: Option<([u8; 32], Value)>,
    pub(super) empty_read: bool,
    pub recovery: Option<&'static str>,
}

pub(super) fn merge(base: &mut Value, overlay: Value) {
    match (base, overlay) {
        (Value::Object(to), Value::Object(from)) => {
            for (key, value) in from {
                merge(to.entry(key).or_insert(Value::Null), value);
            }
        }
        (Value::Object(_), Value::Null) => {}
        (slot, value) => *slot = value,
    }
}

fn effective(raw: &Value, managed: &Value, env: &EnvRefs<'_>) -> (Value, Snapshot) {
    let mut raw = if raw.is_object() {
        raw.clone()
    } else {
        json!({})
    };
    if raw.get("agent").is_some_and(|v| !v.is_object()) {
        raw["agent"] = json!({});
    }
    let mut snapshot = Snapshot::new();
    let mut value = expand_recorded(&raw, env, &mut snapshot, &mut |_| {});
    if managed.is_object() {
        let mut overlay = expand_recorded(managed, env, &mut snapshot, &mut |_| {});
        if let Some(name) = overlay["model"].as_str() {
            overlay["model"] = json!({"default":name});
        }
        if overlay["model"].is_object() {
            if let Some(name) = value["model"].as_str() {
                value["model"] = json!({"default":name});
            }
        }
        merge(&mut value, overlay);
    }
    (normalize_root_model_keys(&value), snapshot)
}

fn decode(bytes: &[u8], parse: &impl Fn(&str) -> Result<Value, String>) -> Result<Value, String> {
    let text = std::str::from_utf8(bytes)
        .map_err(|_| "Invalid configuration encoding")?
        .trim_start_matches('\u{feff}');
    if text.trim().is_empty() {
        Ok(Value::Null)
    } else {
        parse(text)
    }
}

impl EffectiveConfig {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            empty_read: true,
            cache: None,
            recovered: None,
            recovery: None,
        }
    }

    fn read(&self) -> Result<Option<Vec<u8>>, String> {
        super::config_backend::snapshot(&self.path)
            .map_err(|_| "Unable to read profile configuration".to_string())
    }

    fn recover(&mut self, parse: &impl Fn(&str) -> Result<Value, String>) -> Value {
        if let Some(cache) = &self.cache {
            self.recovery = Some("last-known-good");
            return cache.raw.clone();
        }
        if let Some(raw) = load_newest_good_backup(&self.path, parse) {
            self.recovery = Some("last-known-good-backup");
            return raw;
        }
        self.recovery = Some("defaults");
        json!({})
    }

    pub fn load_user_config_effective(
        &mut self,
        options: ReadOptions<'_>,
        env: &EnvRefs<'_>,
        parse: impl Fn(&str) -> Result<Value, String>,
    ) -> Result<Value, String> {
        self.recovery = None;
        self.empty_read = true;
        let managed = options.managed.unwrap_or(&Value::Null);
        if !managed.is_null() && !managed.is_object() {
            return Err("Managed settings must be a mapping".into());
        }
        if let Some(worker) = options.worker_snapshot {
            return Ok(effective(worker, managed, env).0);
        }
        if options.ignore_user {
            return Ok(effective(&Value::Null, managed, env).0);
        }
        let bytes = match self.read() {
            Ok(Some(bytes)) => bytes,
            Ok(None) => return Ok(effective(&Value::Null, managed, env).0),
            Err(e) if options.fail_closed => return Err(e),
            Err(_) => return Ok(effective(&self.recover(&parse), managed, env).0),
        };
        let digest: [u8; 32] = Sha256::digest(&bytes).into();
        let cached = self.cache.as_ref().filter(|c| c.digest == digest);
        let raw = if let Some(hit) = cached {
            self.empty_read = hit.raw == json!({});
            if &hit.overlay == managed && env.env_snapshot_current(&hit.env) {
                return Ok(hit.value.clone());
            }
            hit.raw.clone()
        } else {
            let loaded = match decode(&bytes, &parse) {
                Ok(v) => v,
                Err(e) if options.fail_closed => return Err(e),
                Err(_) => return Ok(effective(&self.recover(&parse), managed, env).0),
            };
            let mapping = loaded.is_object() || loaded.is_null();
            if !mapping {
                if options.fail_closed {
                    return Err("config.yaml root is not a mapping".into());
                }
                return Ok(effective(&self.recover(&parse), managed, env).0);
            }
            if !options.skip_cache_write
                && options.allow_disk_backup
                && self.read().is_ok_and(|v| v.as_ref() == Some(&bytes))
            {
                let _ = backup_config(&self.path, "good", DEFAULT_KEEP);
            }
            if loaded.is_object() {
                loaded
            } else {
                json!({})
            }
        };
        self.empty_read = raw == json!({});
        let (value, snapshot) = effective(&raw, managed, env);
        if !options.skip_cache_write {
            self.recovered = None;
            self.cache = Some(Cached {
                digest,
                raw,
                overlay: managed.clone(),
                env: snapshot,
                value: value.clone(),
            });
        }
        Ok(value)
    }

    pub fn load_user_config_raw_last_good(
        &mut self,
        parse: impl Fn(&str) -> Result<Value, String>,
    ) -> Value {
        self.recovery = None;
        let bytes = match self.read() {
            Ok(Some(bytes)) => bytes,
            Ok(None) => return json!({}),
            Err(_) => return self.recover(&parse),
        };
        let digest: [u8; 32] = Sha256::digest(&bytes).into();
        if let Some(hit) = self.cache.as_ref().filter(|c| c.digest == digest) {
            return hit.raw.clone();
        }
        if let Some((_, value)) = self.recovered.as_ref().filter(|(key, _)| key == &digest) {
            self.recovery = Some("cached-recovery");
            return value.clone();
        }
        let raw = match decode(&bytes, &parse) {
            Ok(Value::Null) => json!({}),
            Ok(v) if v.is_object() => v,
            _ => {
                let value = self.recover(&parse);
                self.recovered = Some((digest, value.clone()));
                return value;
            }
        };
        self.recovered = None;
        raw
    }
}

pub fn load_root_config(
    root: &Path,
    managed_named_worker: bool,
    read_merged_without_secrets: impl FnOnce(&Path) -> Result<Value, String>,
) -> Result<Value, String> {
    if managed_named_worker {
        return Err("Root configuration unavailable in a named profile worker".into());
    }
    read_merged_without_secrets(root)
}

crate::native::failure::named! {
    RootConfigUnavailable: ["RuntimeError", "Exception"],
}

crate::native::inputs::selectors! {
    @module membership;
    Raw {
        agent ["agent"],
    }
}

#[cfg(test)]
mod tests {
    use super::super::config_env_refs::Environment;
    use super::*;
    use std::fs;

    #[test]
    fn worker_snapshot_takes_precedence_and_observes_managed_values() {
        let mut cache = EffectiveConfig::new("unused");
        let raw = json!({"agent":false,"owner":"$\x7bNAME}"});
        let env = Environment::from([("NAME".into(), "local".into())]);
        let managed = json!({"agent":{"max_turns":5}});
        let opts = ReadOptions {
            worker_snapshot: Some(&raw),
            managed: Some(&managed),
            ignore_user: true,
            ..Default::default()
        };
        let value = cache
            .load_user_config_effective(opts, &EnvRefs::refs_read_from(&env), |_| panic!())
            .unwrap();
        assert_eq!(value["agent"]["max_turns"], 5);
        assert_eq!(value["owner"], "local");
        assert!(cache.cache.is_none());
        assert!(load_root_config(Path::new("unused"), true, |_| panic!()).is_err());
    }

    #[test]
    fn torn_edit_reuses_last_good_but_strict_mode_refuses() -> Result<(), String> {
        let dir = std::env::temp_dir().join(format!("amateras-effective-{}", std::process::id()));
        fs::create_dir(&dir).map_err(|e| e.to_string())?;
        let path = dir.join("config.yaml");
        let mut cache = EffectiveConfig::new(&path);
        let parse = |s: &str| serde_json::from_str::<Value>(s).map_err(|e| e.to_string());
        let vars = Environment::new();
        let env = EnvRefs::refs_read_from(&vars);
        fs::write(&path, r#"{"a":1}"#).unwrap();
        cache.load_user_config_effective(ReadOptions::default(), &env, parse)?;
        fs::write(&path, "{").unwrap();
        assert_eq!(cache.load_user_config_raw_last_good(parse)["a"], 1);
        let opts = ReadOptions {
            fail_closed: true,
            ..Default::default()
        };
        assert!(cache.load_user_config_effective(opts, &env, parse).is_err());
        assert_eq!(
            cache.load_user_config_effective(ReadOptions::default(), &env, parse)?["a"],
            1
        );
        fs::remove_dir_all(dir).unwrap();
        Ok(())
    }
}
