//! A profile-local layered read surface. Parser and environment belong to the caller.
use super::{
    config_effective::{merge, EffectiveConfig, ReadOptions},
    config_env_refs::EnvRefs,
    config_read_errors::{section_mapping, ReadOrigin},
    config_strict_read::{require_readable_strict_config, StrictReadCache},
};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ConfigLayer {
    Raw,
    Effective,
    Merged,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum OnReadError {
    Recover,
    Raise,
    Empty,
}

pub struct ConfigRead {
    pub value: Value,
    pub origin: ReadOrigin,
}

pub struct ConfigStore {
    path: PathBuf,
    strict: StrictReadCache,
    effective: EffectiveConfig,
}

pub fn validate_patch_keys(sets: &[&str], unsets: &[&str]) -> Result<(), String> {
    for &key in sets.iter().chain(unsets) {
        if key.trim() != key || key.split('.').any(str::is_empty) {
            return Err(format!("Invalid config key {key:?}"));
        }
    }
    for &set in sets {
        for &unset in unsets {
            if set.split('.').zip(unset.split('.')).all(|(a, b)| a == b) {
                return Err(format!("Overlapping config keys {set:?} and {unset:?}"));
            }
        }
    }
    Ok(())
}

pub fn merge_user_config(defaults: &Value, mut user: Value) -> Value {
    if user.get("agent").is_some() || user.get("max_turns").is_some() {
        let mut agent = section_mapping(&user, "agent");
        if let Some(turns) = user.as_object_mut().and_then(|m| m.remove("max_turns")) {
            if agent["max_turns"].is_null() {
                agent["max_turns"] = turns;
            }
        }
        user["agent"] = agent;
    }
    let mut result = defaults.clone();
    merge(&mut result, user);
    result
}

impl ConfigStore {
    pub fn for_home(home: &Path) -> Self {
        let path = home.join("config.yaml");
        Self {
            effective: EffectiveConfig::new(&path),
            strict: StrictReadCache::default(),
            path,
        }
    }

    pub fn active() -> Result<Self, String> {
        Ok(Self::for_home(
            &crate::amateras_constants::get_amateras_home()?,
        ))
    }

    pub fn config_path(&self) -> &Path {
        &self.path
    }

    pub fn read_raw(
        &mut self,
        policy: OnReadError,
        parse: impl Fn(&str) -> Result<Value, String>,
    ) -> Result<ConfigRead, String> {
        match require_readable_strict_config(&self.strict, &self.path, &parse) {
            Ok(value) => {
                let origin = if value == json!({}) {
                    ReadOrigin::Empty
                } else {
                    ReadOrigin::Loaded
                };
                Ok(ConfigRead { value, origin })
            }
            Err(e) if policy == OnReadError::Raise => Err(e),
            Err(e) => {
                let value = if policy == OnReadError::Recover {
                    self.effective.load_user_config_raw_last_good(parse)
                } else {
                    json!({})
                };
                Ok(ConfigRead {
                    value,
                    origin: ReadOrigin::Failed(e),
                })
            }
        }
    }

    pub fn read(
        &mut self,
        layer: ConfigLayer,
        policy: OnReadError,
        defaults: &Value,
        managed: Option<&Value>,
        env: &EnvRefs<'_>,
        parse: impl Fn(&str) -> Result<Value, String>,
    ) -> Result<ConfigRead, String> {
        if layer == ConfigLayer::Raw {
            return self.read_raw(policy, parse);
        }
        if policy == OnReadError::Empty {
            return Err("Empty fallback only applies to raw settings".into());
        }
        let opts = ReadOptions {
            managed,
            fail_closed: policy == OnReadError::Raise,
            ..Default::default()
        };
        let mut value = self
            .effective
            .load_user_config_effective(opts, env, parse)?;
        let origin = match self.effective.recovery {
            Some(reason) => ReadOrigin::Failed(reason.into()),
            None if self.effective.empty_read => ReadOrigin::Empty,
            None => ReadOrigin::Loaded,
        };
        if layer == ConfigLayer::Merged {
            value = merge_user_config(defaults, value);
        }
        Ok(ConfigRead { value, origin })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlap_checks_segment_boundaries() {
        assert!(validate_patch_keys(&["model.a"], &["model.ab"]).is_ok());
        assert!(validate_patch_keys(&["model.a"], &["model"]).is_err());
        assert!(validate_patch_keys(&["model"], &["model.a"]).is_err());
        assert!(validate_patch_keys(&[], &["x..a"]).is_err());
    }

    #[test]
    fn legacy_turn_limit_preserves_explicit_nested_value() {
        let user = json!({"max_turns":5, "agent":{"max_turns":2}});
        assert_eq!(
            merge_user_config(&json!({}), user),
            json!({"agent":{"max_turns":2}})
        );
        assert_eq!(
            merge_user_config(&json!({}), json!({"max_turns":5,"agent":false})),
            json!({"agent":{"max_turns":5}})
        );
    }
}
