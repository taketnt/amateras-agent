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

#[test]
fn snapshots_follow_only_matching_markers_and_retract_grants() {
    use serde_json::json;
    let pair = |value: &str| {
        Environment::from([
            ("A".into(), value.into()),
            (
                "AMATERAS_BRIDGED_A".into(),
                bridged_env_digest(Some(value)).unwrap(),
            ),
        ])
    };
    let mut scope = pair("before");
    let live = pair("after");
    scope.insert("GATEWAY_ALLOW_ALL_USERS".into(), "1".into());
    follow_bridged_env(&mut scope, &live, None);
    assert_eq!(scope, live);
    follow_bridged_env(&mut scope, &Environment::new(), None);
    assert!(scope.is_empty());
    scope = pair("before");
    scope.insert("A".into(), "manual".into());
    follow_bridged_env(&mut scope, &live, None);
    drop_bridge_markers(&mut scope);
    assert_eq!(scope, Environment::from([("A".into(), "manual".into())]));
    let mut inherited = live;
    drop_bridge_markers(&mut inherited);
    assert!(inherited.is_empty());
    assert_eq!(bridged_text(&json!(["a", true, null, 3])), "a,True,None,3");
    assert!(check_bridged_env("a=b", &json!("value")).is_err());
    assert!(check_bridged_env("A", &json!("a\0b")).is_err());
    assert!(check_bridged_env("", &Value::Null).is_ok());
}

crate::native::inputs::selectors! {
    @module membership;
    Live {
        gateway_allow_all_users ["GATEWAY_ALLOW_ALL_USERS"],
    }
}

crate::native::inputs::edits! {
    Scope {
        pop_gateway_allow_all_users remove ["GATEWAY_ALLOW_ALL_USERS"] => null,
    }
}
