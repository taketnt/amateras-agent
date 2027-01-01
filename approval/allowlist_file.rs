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

#[test]
fn malformed_lists_and_concurrent_edits_fail_closed() {
    assert!(allowlist_of(&json!({"command_allowlist":["a",1]})).is_empty());
    let mut config = json!({"command_allowlist":["added"]});
    let live = json!({"command_allowlist":["other"]});
    assert!(roll_back_allowlist(
        &mut config,
        Some(&live),
        None,
        &["added".into()],
        |_, _| panic!()
    )
    .is_err());
    roll_back_allowlist(
        &mut config,
        None,
        None,
        &["added".into()],
        |restored, expected| {
            assert_eq!(expected, &json!(["added"]));
            assert!(restored.get(KEY).is_none());
            Ok(())
        },
    )
    .unwrap();
    assert!(config.get(KEY).is_none());
}

crate::hermes_cli::config::readers! {
    Config {
        command_allowlist,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Config {
        command_allowlist,
    }
}

crate::native::inputs::edits! {
    Config {
        pop_command_allowlist remove ["command_allowlist"] => null,
    }
}

crate::native::inputs::assign! {
    Config {
        set_command_allowlist ["command_allowlist"],
    }
}
