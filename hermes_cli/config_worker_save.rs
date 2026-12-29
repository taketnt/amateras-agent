//! Preserve intervening profile edits when saving from a frozen worker.
use serde_json::{Map, Value};
use std::collections::BTreeMap;

/// None means the key was absent. Some(Value::Null) is an explicit null.
pub type EditBase = BTreeMap<String, Option<Value>>;

pub struct FrozenWorker<'a> {
    pub loaded: &'a Value,
    pub snapshot: &'a Value,
    /// Set only for workers launched with user configuration bypassed.
    pub bypass_defaults: Option<&'a Value>,
}

fn merge_mapping(raw: &Value, patch: &Value, root: bool) -> Value {
    let (Some(base), Some(overrides)) = (raw.as_object(), patch.as_object()) else {
        return patch.clone();
    };
    let mut result = base.clone();
    for (key, value) in overrides {
        if let Some(old) = base.get(key).filter(|v| v.is_object()) {
            if value.is_object() {
                result.insert(key.clone(), merge_mapping(old, value, false));
                continue;
            }
            if !root && value.is_null() {
                continue;
            }
        }
        result.insert(key.clone(), value.clone());
    }
    Value::Object(result)
}

pub fn merge_partial_save(raw: &Value, overrides: &Value) -> Value {
    merge_mapping(raw, overrides, true)
}

pub fn schema_default_branch(snapshot: &Value, defaults: &Value) -> Value {
    let (Some(source), Some(schema)) = (snapshot.as_object(), defaults.as_object()) else {
        return snapshot.clone();
    };
    let mut result = Map::new();
    for (key, value) in source {
        let kept = match schema.get(key) {
            Some(default) if default == value => continue,
            Some(default) if default.is_object() && value.is_object() => {
                let nested = schema_default_branch(value, default);
                if nested.as_object().is_some_and(Map::is_empty) {
                    continue;
                }
                nested
            }
            _ => value.clone(),
        };
        result.insert(key.clone(), kept);
    }
    Value::Object(result)
}

fn three_way(live: &Value, desired: &Value, base: &Value, frozen: &Value) -> Value {
    if desired == base {
        return live.clone();
    }
    match (live, desired, base) {
        (Value::Object(current), Value::Object(wanted), Value::Object(before)) => {
            let mut merged = current.clone();
            for (key, value) in wanted {
                let Some(prior) = before.get(key) else {
                    merged.insert(key.clone(), value.clone());
                    continue;
                };
                if prior == value {
                    continue;
                }
                let mut now = current.get(key).unwrap_or(&Value::Null);
                if (prior.is_object() && !now.is_object()) || (prior.is_array() && !now.is_array())
                {
                    if current.contains_key(key) || frozen.get(key).is_some() {
                        continue;
                    }
                    now = prior;
                }
                let original = frozen.get(key).unwrap_or(&Value::Null);
                merged.insert(key.clone(), three_way(now, value, prior, original));
            }
            Value::Object(merged)
        }
        (Value::Array(current), Value::Array(wanted), Value::Array(before)) => {
            let mut kept: Vec<_> = current
                .iter()
                .filter(|v| !before.contains(v) || wanted.contains(v))
                .cloned()
                .collect();
            let additions: Vec<_> = wanted
                .iter()
                .filter(|v| !before.contains(v) && !kept.contains(v))
                .cloned()
                .collect();
            kept.extend(additions);
            Value::Array(kept)
        }
        _ => desired.clone(),
    }
}

pub fn rebase_for_save(
    config: &Value,
    live_raw: &Value,
    merge_existing: bool,
    edit_base: Option<&EditBase>,
    worker: Option<FrozenWorker<'_>>,
) -> Result<Value, &'static str> {
    if !config.is_object() || !live_raw.is_object() {
        return Err("expected configuration mappings");
    }
    let Some(worker) = worker else {
        return Ok(if merge_existing {
            merge_partial_save(live_raw, config)
        } else {
            config.clone()
        });
    };
    let mut base = worker.loaded.clone();
    let mut frozen = match worker.bypass_defaults {
        Some(defaults) => schema_default_branch(worker.snapshot, defaults),
        None => worker.snapshot.clone(),
    };
    let (Some(loaded), Some(original)) = (base.as_object_mut(), frozen.as_object_mut()) else {
        return Err("expected frozen configuration mappings");
    };
    for (key, value) in edit_base.into_iter().flatten() {
        if let Some(value) = value {
            loaded.insert(key.clone(), value.clone());
            original.insert(key.clone(), value.clone());
        } else {
            loaded.remove(key);
            original.remove(key);
        }
    }
    Ok(three_way(live_raw, config, &base, &frozen))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn edits_do_not_restore_removed_permissions() {
        let base = json!({"rules":["keep","remove"],"settings":{"a":1},"drop":1});
        let config = json!({"rules":["keep","add"],"settings":{"a":2}});
        let live = json!({"rules":["remove","other"],"drop":2});
        assert_eq!(
            three_way(&live, &config, &base, &base),
            json!({"rules":["other","add"],"drop":2})
        );
        let changed = json!({"settings":false});
        assert_eq!(three_way(&changed, &config, &base, &base), changed);
    }

    #[test]
    fn empty_operator_list_and_bypassed_default_are_distinct() {
        let base = json!({"allow":[]});
        let config = json!({"allow":["one"]});
        let apply = |defaults| {
            let worker = FrozenWorker {
                loaded: &base,
                snapshot: &base,
                bypass_defaults: defaults,
            };
            rebase_for_save(&config, &json!({}), true, None, Some(worker)).unwrap()
        };
        assert_eq!(apply(None), json!({}));
        assert_eq!(apply(Some(&base)), config);
        let worker = FrozenWorker {
            loaded: &base,
            snapshot: &base,
            bypass_defaults: None,
        };
        let edits = EditBase::from([("allow".into(), None)]);
        assert_eq!(
            rebase_for_save(&base, &json!({}), true, Some(&edits), Some(worker)).unwrap(),
            base
        );
    }

    #[test]
    fn top_level_and_nested_nulls_use_distinct_rules() {
        let raw = json!({"root":{"section":{"a":1},"keep":2},"other":{"x":1}});
        let patch = json!({"root":{"section":null},"other":null});
        assert_eq!(
            merge_partial_save(&raw, &patch),
            json!({"root":raw["root"],"other":null})
        );
    }
}
