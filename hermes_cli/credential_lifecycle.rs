//! Prepare profile-local changes without modifying the process environment.
use super::{
    config::prefix_env_var_name_deny_prefixes,
    config_credential_values::{is_redacted_credential_value, normalize_env_value_for_write},
    config_env_routing::valid_name,
};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

pub fn permitted_name(key: &str) -> bool {
    let upper = key.to_ascii_uppercase();
    valid_name(key)
        && !prefix_env_var_name_deny_prefixes(&upper)
        && !matches!(
            upper.as_str(),
            "PATH"
                | "HOME"
                | "SHELL"
                | "ENV"
                | "BASH_ENV"
                | "ZDOTDIR"
                | "CDPATH"
                | "IFS"
                | "GIT_SSH_COMMAND"
                | "GIT_ASKPASS"
                | "SSH_ASKPASS"
                | "NODE_OPTIONS"
                | "PYTHONPATH"
                | "PYTHONHOME"
                | "RUSTC_WRAPPER"
                | "AMATERAS_HOME"
                | "HERMES_HOME"
        )
}

/// Touch only exact copies. In keyed providers, api is an address.
pub fn reconcile_mirrors(config: &mut Value, old: &str, replacement: Option<&str>) -> Vec<String> {
    if old.is_empty()
        || replacement == Some(old)
        || super::config_secret_refs::is_env_reference(old)
    {
        return vec![];
    }
    let mut touched = vec![];
    let mut fix = |row: &mut Value, path: String, legacy: bool| {
        let Some(map) = row.as_object_mut() else {
            return;
        };
        for field in ["api_key", "api"] {
            if (field == "api" && !legacy) || map.get(field).and_then(Value::as_str) != Some(old) {
                continue;
            }
            if let Some(next) = replacement {
                map.insert(field.into(), json!(next));
            } else {
                map.remove(field);
            }
            touched.push(format!("{path}.{field}"))
        }
    };
    if let Some(row) = config.get_mut("model") {
        fix(row, "model".into(), true)
    }
    for section in ["auxiliary", "custom_providers", "providers"] {
        match config.get_mut(section) {
            Some(Value::Object(rows)) => {
                for (key, row) in rows {
                    fix(row, format!("{section}.{key}"), section != "providers")
                }
            }
            Some(Value::Array(rows)) if section == "custom_providers" => {
                for (i, row) in rows.iter_mut().enumerate() {
                    fix(row, format!("{section}.{i}"), true)
                }
            }
            _ => {}
        }
    }
    touched
}

pub fn prune_env_entries(pool: &mut Value, key: &str) -> BTreeSet<String> {
    let mut changed = BTreeSet::new();
    let source = format!("env:{key}");
    if let Some(map) = pool.as_object_mut() {
        map.retain(|provider, rows| {
            let Some(list) = rows.as_array_mut() else {
                return true;
            };
            let size = list.len();
            list.retain(|v| v["source"] != source);
            if size == list.len() {
                return true;
            }
            changed.insert(provider.clone());
            !list.is_empty()
        })
    }
    changed
}

/// The host persists the complete snapshot in one transaction. Do not
/// serialize this type into a Web response or diagnostic message.
#[derive(Clone, PartialEq)]
pub struct Credentials {
    pub variables: BTreeMap<String, String>,
    pub config: Value,
    pub pool: Value,
    pub model_cache: BTreeMap<String, Value>,
    pub suppressed: BTreeSet<(String, String)>,
}
impl Default for Credentials {
    fn default() -> Self {
        Self {
            variables: BTreeMap::new(),
            config: json!({}),
            pool: json!({}),
            model_cache: BTreeMap::new(),
            suppressed: BTreeSet::new(),
        }
    }
}
pub struct Change {
    pub next: Credentials,
    pub response: Value,
    pub refresh: BTreeSet<String>,
}
impl Credentials {
    pub fn prepare(
        &self,
        key: &str,
        value: Option<&str>,
        providers: &[String],
    ) -> Result<Change, u16> {
        if !permitted_name(key) {
            return Err(400);
        }
        if !self.config.is_object() || !self.pool.is_object() {
            return Err(503);
        }
        let mut next = self.clone();
        let mut refresh: BTreeSet<String> = providers
            .iter()
            .filter(|name| !name.is_empty())
            .cloned()
            .collect();
        let old = self.variables.get(key).map(String::as_str).unwrap_or("");
        let source = format!("env:{key}");
        let response = if let Some(raw) = value {
            if raw.is_empty()
                || raw.trim().is_empty()
                || is_redacted_credential_value(raw)
                || super::web_routers::_common::is_preview(raw.trim())
                || normalize_env_value_for_write(key, raw).as_deref() != Ok(raw)
            {
                return Err(400);
            }
            next.variables.insert(key.into(), raw.into());
            let paths = reconcile_mirrors(&mut next.config, old, Some(raw));
            // Never leave stale pool data in front of the updated environment.
            if raw != old {
                refresh.extend(prune_env_entries(&mut next.pool, key))
            }
            refresh.extend(
                self.suppressed
                    .iter()
                    .filter(|(_, s)| s == &source)
                    .map(|(p, _)| p.clone()),
            );
            for provider in &refresh {
                next.suppressed.remove(&(provider.clone(), source.clone()));
            }
            json!({"ok":true,"key":key,"config_updates":paths})
        } else {
            let removed = next.variables.remove(key).is_some();
            let pruned = prune_env_entries(&mut next.pool, key);
            if !removed && pruned.is_empty() {
                return Err(404);
            }
            refresh.extend(pruned.iter().cloned());
            for provider in &refresh {
                next.suppressed.insert((provider.clone(), source.clone()));
                next.model_cache.remove(provider);
            }
            let paths = reconcile_mirrors(&mut next.config, old, None);
            json!({"ok":true,"key":key,"removed":removed,"found":true,"providers":refresh,"pool_pruned":pruned,"config_scrubbed":paths})
        };
        Ok(Change {
            next,
            response,
            refresh,
        })
    }
}
