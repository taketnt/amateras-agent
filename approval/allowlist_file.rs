//! Only an unambiguous list of strings can grant a command pattern.
use serde_json::{json, Value};
use std::collections::BTreeSet;
pub const KEY: &str = "command_allowlist";
pub fn allowlist_of(config: &Value) -> BTreeSet<String> {
    let Some(raw) = config.get(KEY) else {
        return BTreeSet::new();
    };
    let items = match raw {
        Value::String(s) => serde_json::from_str::<Vec<String>>(s).ok(),
        _ => serde_json::from_value::<Vec<String>>(raw.clone()).ok(),
    };
    items
        .unwrap_or_default()
        .into_iter()
        .filter(|s| !s.trim().is_empty())
        .collect()
}
/// The host must compare and swap the expected field during the save.
pub fn roll_back_allowlist(
    config: &mut Value,
    live: Option<&Value>,
    prior: Option<Value>,
    written: &[String],
    save: impl FnOnce(&Value, &Value) -> Result<(), String>,
) -> Result<(), String> {
    let expected = json!(written);
    let mut restored = live.unwrap_or(config).clone();
    if restored.get(KEY) != Some(&expected) {
        return Err("allowlist changed concurrently".into());
    }
    let map = restored.as_object_mut().ok_or("invalid configuration")?;
    match prior {
        Some(value) => {
            map.insert(KEY.into(), value);
        }
        None => {
            map.remove(KEY);
        }
    }
    save(&restored, &expected)?;
    *config = restored;
    Ok(())
}
