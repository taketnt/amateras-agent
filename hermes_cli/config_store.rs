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

use super::config::{split_key_path, step};
use super::config_backend::{update_config, ExpectedVersion, WriteReceipt};
use std::collections::{BTreeMap, BTreeSet};

/// All keys are interpreted against the same input, including list indexes.
#[derive(Clone, Debug, Default)]
pub struct ConfigPatch {
    pub set: BTreeMap<String, Value>,
    pub unset: Vec<String>,
}
#[derive(PartialEq, Eq, PartialOrd, Ord, Debug, Clone)]
enum Part {
    Field(String),
    Index(usize),
}

fn resolve(mut node: &Value, key: &str, remove: bool) -> Result<Vec<Part>, String> {
    let parts = split_key_path(key)?;
    let mut tail = parts.as_slice();
    let mut result = Vec::new();
    let mut missing = false;
    while !tail.is_empty() {
        let (name, n) = step(node, tail);
        tail = &tail[n..];
        if let Some(items) = node.as_array() {
            let i = name.parse::<usize>().map_err(|_| "expected list index")?;
            node = items.get(i).ok_or("index outside list")?;
            result.push(Part::Index(i));
        } else {
            if !missing && !node.is_object() {
                return Err("cannot traverse scalar".into());
            }
            if let Some(child) = node.get(&name) {
                node = child;
            } else {
                if remove {
                    return Err("key not set".into());
                }
                let prefix = format!("{name}.");
                if !tail.is_empty()
                    && node
                        .as_object()
                        .is_some_and(|m| m.keys().any(|k| k.starts_with(&prefix)))
                {
                    return Err("ambiguous dotted key".into());
                }
                missing = true;
                node = &Value::Null;
            }
            result.push(Part::Field(name));
        }
    }
    Ok(result)
}

fn check_distinct<T: Ord>(paths: &[Vec<T>]) -> Result<(), String> {
    if paths.windows(2).any(|pair| pair[1].starts_with(&pair[0])) {
        return Err("overlapping configuration paths".into());
    }
    Ok(())
}

pub fn validate_patch_keys(sets: &[&str], unsets: &[&str]) -> Result<(), String> {
    if sets.len() + unsets.len() > 4096 {
        return Err("too many configuration changes".into());
    }
    let mut paths = sets
        .iter()
        .chain(unsets)
        .map(|s| split_key_path(s))
        .collect::<Result<Vec<_>, _>>()?;
    paths.sort();
    check_distinct(&paths)
}

fn path_name(path: &[Part]) -> String {
    path.iter()
        .map(|p| match p {
            Part::Field(k) => k.clone(),
            Part::Index(i) => i.to_string(),
        })
        .collect::<Vec<_>>()
        .join(".")
}

// Normalize index aliases only inside lists. A mapping can legally
// contain two unrelated keys named "01" and "1".
fn lock_name(mut doc: &Value, key: &str) -> Result<String, String> {
    let parts = split_key_path(key)?;
    let mut tail = parts.as_slice();
    let mut names = Vec::new();
    while !tail.is_empty() {
        let (mut name, n) = step(doc, tail);
        if let Some(items) = doc.as_array() {
            if let Ok(index) = name.parse::<usize>() {
                name = index.to_string();
                doc = items.get(index).unwrap_or(&Value::Null);
            } else {
                doc = &Value::Null;
            }
        } else {
            doc = doc.get(&name).unwrap_or(&Value::Null);
        }
        names.push(name);
        tail = &tail[n..];
    }
    Ok(names.join("."))
}

fn check_list_removal(parent: &[Part], index: usize, locks: &[String]) -> Result<(), String> {
    let prefix = if parent.is_empty() {
        String::new()
    } else {
        format!("{}.", path_name(parent))
    };
    if locks.iter().any(|name| {
        name.strip_prefix(&prefix)
            .and_then(|tail| tail.split('.').next()?.parse::<usize>().ok())
            .is_some_and(|locked| locked >= index)
    }) {
        return Err("cannot move a managed list item".into());
    }
    Ok(())
}

fn change(
    node: &mut Value,
    path: &[Part],
    depth: usize,
    value: Option<Value>,
    locks: &[String],
) -> Result<(), String> {
    let (head, rest) = path[depth..]
        .split_first()
        .ok_or("empty configuration path")?;
    match head {
        Part::Field(k) => {
            let obj = node.as_object_mut().ok_or("expected mapping")?;
            if rest.is_empty() {
                match value {
                    Some(v) => {
                        obj.insert(k.clone(), v);
                    }
                    None => {
                        obj.remove(k).ok_or("key not set")?;
                    }
                }
            } else {
                let deleting = value.is_none();
                let child = obj.entry(k.clone()).or_insert_with(|| json!({}));
                change(child, path, depth + 1, value, locks)?;
                if deleting && child.as_object().is_some_and(|o| o.is_empty()) {
                    obj.remove(k);
                }
            }
        }
        Part::Index(i) => {
            let items = node.as_array_mut().ok_or("expected list")?;
            let child = items.get_mut(*i).ok_or("index outside list")?;
            if !rest.is_empty() {
                let deleting = value.is_none();
                change(child, path, depth + 1, value, locks)?;
                // Prune only a mapping emptied by this deletion. An empty
                // list, or an explicitly assigned {}, is still a value.
                if !deleting || !child.as_object().is_some_and(|obj| obj.is_empty()) {
                    return Ok(());
                }
            } else if let Some(v) = value {
                *child = v;
                return Ok(());
            }
            check_list_removal(&path[..depth], *i, locks)?;
            items.remove(*i);
        }
    }
    Ok(())
}
impl ConfigPatch {
    pub fn apply(&self, doc: &Value, locked: &[&str]) -> Result<Value, String> {
        let sets = self.set.keys().map(String::as_str).collect::<Vec<_>>();
        let unsets = self.unset.iter().map(String::as_str).collect::<Vec<_>>();
        validate_patch_keys(&sets, &unsets)?;
        let locks = locked
            .iter()
            .map(|key| lock_name(doc, key))
            .collect::<Result<Vec<_>, _>>()?;
        let mut edits = BTreeMap::new();
        let mut names = BTreeSet::new();
        for (key, value) in self
            .set
            .iter()
            .map(|(k, v)| (k, Some(v)))
            .chain(self.unset.iter().map(|k| (k, None)))
        {
            let path = resolve(doc, key, value.is_none())?;
            let name = path_name(&path);
            if locks
                .iter()
                .any(|lock| lock.split('.').zip(name.split('.')).all(|(a, b)| a == b))
            {
                return Err("managed configuration path".into());
            }
            if !names.insert(name) || edits.insert(path, value).is_some() {
                return Err("duplicate configuration target".into());
            }
        }
        check_distinct(&edits.keys().cloned().collect::<Vec<_>>())?;
        let mut result = doc.clone();
        // Apply assignments before pruning, so replacing the only field
        // of a list entry cannot briefly remove it and shift every sibling.
        for (path, value) in &edits {
            if let Some(value) = value {
                change(&mut result, path, 0, Some((*value).clone()), &locks)?;
            }
        }
        // Verify dotted names while indexes still refer to the input.
        for key in self.set.keys() {
            if resolve(&result, key, true)? != resolve(doc, key, false)? {
                return Err("ambiguous dotted key".into());
            }
        }
        for (path, value) in edits.into_iter().rev() {
            if value.is_none() {
                change(&mut result, &path, 0, None, &locks)?;
            }
        }
        Ok(result)
    }
}

impl ConfigStore {
    /// Read without implicitly importing the process environment.
    pub fn read_local_layer(
        &mut self,
        layer: ConfigLayer,
        policy: OnReadError,
        managed: Option<&Value>,
        env: &EnvRefs<'_>,
    ) -> Result<ConfigRead, String> {
        super::config_backend::require_file_tooling()?;
        let defaults = super::config_defaults::default_config();
        if super::config_backend::user_config_ignored() {
            let mut value = json!({});
            if layer != ConfigLayer::Raw {
                value = self.effective.load_user_config_effective(
                    ReadOptions {
                        managed,
                        ignore_user: true,
                        ..Default::default()
                    },
                    env,
                    super::config_backend::parse,
                )?;
            }
            if layer == ConfigLayer::Merged {
                value = merge_user_config(&defaults, value)
            }
            return Ok(ConfigRead {
                origin: ReadOrigin::Empty,
                value,
            });
        }
        self.read(
            layer,
            policy,
            &defaults,
            managed,
            env,
            super::config_backend::parse,
        )
    }

    /// Rebase an explicit user edit on the current raw profile. Never persist
    /// unchanged defaults or environment expansions from a frozen worker.
    pub fn save_worker(
        &mut self,
        desired: &Value,
        worker: super::config_worker_save::FrozenWorker<'_>,
        base: Option<&super::config_worker_save::EditBase>,
        locked: &[&str],
    ) -> Result<WriteReceipt, String> {
        let home = self.path.parent().ok_or("missing profile home")?;
        let receipt = update_config(home, ExpectedVersion::Any, |doc| {
            // Compare list members in their original form. Expanded names or
            // values would look like new items and could be written literally.
            let vars = super::config_env_refs::Environment::new();
            let env = super::config_env_refs::EnvRefs::refs_read_from(&vars);
            let mut requested = desired.clone();
            let mut loaded = worker.loaded.clone();
            for item in [&mut requested, &mut loaded] {
                super::config::preserve_env_ref_templates(
                    item,
                    worker.snapshot,
                    worker.loaded,
                    &env,
                );
            }
            let normalized = super::config_worker_save::FrozenWorker {
                loaded: &loaded,
                ..worker
            };
            let new = super::config_worker_save::rebase_for_save(
                &requested,
                doc,
                true,
                base,
                Some(normalized),
            )?;
            for key in locked {
                let parts = split_key_path(key)?;
                if super::config::lookup(doc, &parts) != super::config::lookup(&new, &parts) {
                    return Err("managed configuration path".into());
                }
            }
            *doc = new;
            Ok(())
        })?;
        if receipt.changed {
            self.strict.retire_home(home);
        }
        Ok(receipt)
    }

    pub fn cas_version(&self) -> Result<ExpectedVersion, String> {
        super::config_backend::read_versioned(self.path.parent().ok_or("missing profile home")?)
            .map(|(_, v)| v)
    }
    pub fn patch_keys(
        &mut self,
        patch: &ConfigPatch,
        expected: ExpectedVersion,
        locked: &[&str],
    ) -> Result<WriteReceipt, String> {
        let home = self.path.parent().ok_or("missing profile home")?;
        let receipt = update_config(home, expected, |doc| {
            *doc = patch.apply(doc, locked)?;
            Ok(())
        })?;
        if receipt.changed {
            self.strict.retire_home(home);
        }
        Ok(receipt)
    }
    pub fn set_key(
        &mut self,
        key: &str,
        value: Value,
        expected: ExpectedVersion,
        locked: &[&str],
    ) -> Result<WriteReceipt, String> {
        self.patch_keys(
            &ConfigPatch {
                set: BTreeMap::from([(key.into(), value)]),
                ..Default::default()
            },
            expected,
            locked,
        )
    }
    pub fn unset_key(
        &mut self,
        key: &str,
        expected: ExpectedVersion,
        locked: &[&str],
    ) -> Result<WriteReceipt, String> {
        self.patch_keys(
            &ConfigPatch {
                unset: vec![key.into()],
                ..Default::default()
            },
            expected,
            locked,
        )
    }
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

crate::native::records::labels! {
    ConfigLayer {
        Raw => "raw",
        Effective => "effective",
        Merged => "merged",
    }
}

crate::native::records::labels! {
    OnReadError {
        Recover => "recover",
        Raise => "raise",
        Empty => "empty",
    }
}

crate::native::inputs::required! {
    UserConfig {
        max_turns,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    UserConfig {
        agent ["agent"],
        max_turns ["max_turns"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    AgentUser {
        max_turns,
    }
}

crate::native::inputs::edits! {
    UserConfig {
        pop_max_turns remove ["max_turns"] => null,
    }
}

crate::native::inputs::assign! {
    AgentUser {
        set_max_turns ["max_turns"],
    }
}

crate::native::inputs::checks! {
    AgentUser {
        max_turns_is_null ["max_turns"] eq => null,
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
