//! Apply a consistent environment snapshot without modifying the global process environment.
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
pub type Environment = BTreeMap<String, String>;
pub const BRIDGED_ENV_MARKER_PREFIX: &str = "AMATERAS_BRIDGED_";
pub fn bridged_env_digest(value: Option<&str>) -> Option<String> {
    value.map(|s| format!("sha256:{:x}", Sha256::digest(s.as_bytes())))
}
fn scalar(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Bool(true) => "True".into(),
        Value::Bool(false) => "False".into(),
        Value::Null => "None".into(),
        _ => v.to_string(),
    }
}
pub fn bridged_text(v: &Value) -> String {
    if let Some(a) = v.as_array() {
        a.iter().map(scalar).collect::<Vec<_>>().join(",")
    } else {
        scalar(v)
    }
}
pub fn check_bridged_env(name: &str, v: &Value) -> Result<(), &'static str> {
    if v.is_null() {
        return Ok(());
    }
    if name.contains('\0') || bridged_text(v).contains('\0') {
        return Err("embedded null byte");
    }
    if name.is_empty() || name.contains('=') {
        return Err("illegal environment variable name");
    }
    Ok(())
}
fn matches_marker(env: &Environment, name: &str, key: &str) -> bool {
    env.get(key)
        .is_some_and(|s| bridged_env_digest(env.get(name).map(String::as_str)).as_ref() == Some(s))
}
pub fn drop_bridge_markers(env: &mut Environment) {
    let keys: Vec<_> = env
        .keys()
        .filter(|k| {
            k.to_ascii_uppercase()
                .starts_with(BRIDGED_ENV_MARKER_PREFIX)
        })
        .cloned()
        .collect();
    for key in &keys {
        let name = &key[BRIDGED_ENV_MARKER_PREFIX.len()..];
        if !name.is_empty() && matches_marker(env, name, key) {
            env.remove(name);
        }
    }
    for key in keys {
        env.remove(&key);
    }
}
pub fn follow_bridged_env(scope: &mut Environment, live: &Environment, grant: Option<bool>) {
    if grant.is_none() && !live.contains_key("GATEWAY_ALLOW_ALL_USERS") {
        scope.remove("GATEWAY_ALLOW_ALL_USERS");
    }
    let names: BTreeSet<_> = scope
        .keys()
        .chain(live.keys())
        .filter_map(|k| k.strip_prefix(BRIDGED_ENV_MARKER_PREFIX))
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect();
    let mut removed = Vec::new();
    for name in names {
        let key = format!("{BRIDGED_ENV_MARKER_PREFIX}{name}");
        if scope.contains_key(&name) && !matches_marker(scope, &name, &key) {
            continue;
        }
        if matches_marker(live, &name, &key) {
            scope.insert(name.clone(), live[&name].clone());
            scope.insert(key.clone(), live[&key].clone());
        } else if !live.contains_key(&name) && !live.contains_key(&key) {
            removed.extend([name, key]);
        }
    }
    for key in removed {
        scope.remove(&key);
    }
}
