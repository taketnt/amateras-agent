//! Retry comparison for a frozen local session creation request. Never logs field values.
use serde_json::{Map, Value};
use std::collections::BTreeSet;

const SECRET: [&str; 13] = [
    "KEY",
    "TOKEN",
    "SECRET",
    "PASSWORD",
    "CREDENTIAL",
    "PASSWD",
    "AUTH",
    "DSN",
    "WEBHOOK",
    "CREDS",
    "BEARER",
    "APIKEY",
    "COOKIE",
];
pub fn is_secret_env_name(name: &str) -> bool {
    let upper = name.to_uppercase();
    SECRET.iter().any(|s| upper.contains(s))
}

type Object = Map<String, Value>;
const INVALID: &str = "invalid session creation request";

fn list(value: &Value) -> Result<Vec<&str>, &'static str> {
    value
        .as_array()
        .ok_or(INVALID)?
        .iter()
        .map(|v| v.as_str().ok_or(INVALID))
        .collect()
}

/// With no saved filtering rules this validates and orders the original environment.
pub fn normalise_client_env(value: &Value, rules: Option<&Value>) -> Result<Value, &'static str> {
    let vars = value.as_object().ok_or(INVALID)?;
    if vars.len() > 256 {
        return Err(INVALID);
    }
    let mut size = 0;
    for (name, value) in vars {
        size += name.chars().count() + value.as_str().ok_or(INVALID)?.chars().count();
        if size > 256 * 1024 {
            return Err(INVALID);
        }
    }
    let Some(rules) = rules else {
        return Ok(value.clone());
    };
    let (behavior, names, prefixes) = (
        list(&rules["behaviour"])?,
        list(&rules["names"])?,
        list(&rules["prefixes"])?,
    );
    let secret = if rules["secret"].is_null() {
        SECRET.to_vec()
    } else {
        list(&rules["secret"])?
    };
    let mut kept = Object::new();
    for (name, v) in vars {
        let upper = name.to_uppercase();
        if behavior.contains(&name.as_str())
            || (!name.starts_with("AMATERAS_")
                && !name.starts_with("HERMES_")
                && !secret.iter().any(|s| upper.contains(s))
                && (names.contains(&name.as_str()) || prefixes.iter().any(|p| name.starts_with(p))))
        {
            kept.insert(name.clone(), v.clone());
        }
    }
    Ok(Value::Object(kept))
}

pub fn retry_matches(committed: &Value, request: &Value) -> bool {
    if !committed.is_object() || !request.is_object() {
        return false;
    }
    let stored = &committed["client_env_json"];
    let Some(env) = request.get("client_env") else {
        return stored.is_null();
    };
    let Some(saved) = stored
        .as_str()
        .and_then(|s| serde_json::from_str::<Value>(s).ok())
    else {
        return false;
    };
    let rules = match &committed["client_env_rules_json"] {
        Value::Null => None,
        Value::String(s) => match serde_json::from_str::<Value>(s) {
            Ok(Value::Null) => None,
            Ok(r) => Some(r),
            Err(_) => return false,
        },
        _ => return false,
    };
    normalise_client_env(env, rules.as_ref()).is_ok_and(|v| v == saved)
}

fn parse(s: &str) -> Result<Object, &'static str> {
    serde_json::from_str(s).map_err(|_| INVALID)
}
fn client_request(mut obj: Object, derived: Option<&[&str]>) -> Object {
    obj.remove("desktop_local");
    if derived.is_none() {
        obj.remove("route_derived");
    }
    if obj.contains_key("model_requested") {
        obj.remove("model");
        for name in derived.unwrap_or(&["base_url"]) {
            obj.remove(*name);
        }
    }
    obj
}
fn derived_names(obj: &Object) -> Result<Option<Vec<&str>>, &'static str> {
    let Some(v) = obj.get("route_derived").filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    let names = list(v)?;
    if names.iter().any(|s| !matches!(*s, "provider" | "base_url")) {
        return Err(INVALID);
    }
    Ok(Some(names))
}

pub fn changed_request_fields(saved: &str, retry: &str) -> Result<Vec<String>, &'static str> {
    let (a, b) = (parse(saved)?, parse(retry)?);
    let (da, db) = (derived_names(&a)?, derived_names(&b)?);
    let x = client_request(a.clone(), da.as_deref());
    let y = client_request(b.clone(), da.as_deref());
    if x == y {
        return Ok(vec![]);
    }
    let mut fallback = b.clone();
    if b.get("model_requested").unwrap_or(&Value::Null) == b.get("model").unwrap_or(&Value::Null) {
        fallback.remove("model_requested");
        fallback.remove("route_derived");
    }
    if a == fallback {
        return Ok(vec![]);
    }
    let mut changed: BTreeSet<String> = x
        .keys()
        .chain(y.keys())
        .filter(|k| *k != "route_derived" && x.get(*k) != y.get(*k))
        .cloned()
        .collect();
    let (da, db) = (da.unwrap_or_default(), db.unwrap_or_default());
    for name in ["provider", "base_url"] {
        let sent = da.contains(&name) && !db.contains(&name) && b.contains_key(name)
            || db.contains(&name) && !da.contains(&name) && a.contains_key(name);
        if sent {
            changed.insert(name.to_owned());
            if name == "base_url"
                && [(&a, &b), (&b, &a)].iter().any(|(u, v)| {
                    u.get("model_requested")
                        .is_some_and(|m| !m.is_null() && Some(m) == v.get("model"))
                })
            {
                changed.remove("model");
                changed.remove("model_requested");
            }
        } else if da.contains(&name) || db.contains(&name) {
            changed.remove(name);
        }
    }
    if changed.is_empty() {
        changed.insert("request".into());
    }
    Ok(changed.into_iter().collect())
}
pub fn same_create_request(saved: &str, retry: &str) -> bool {
    changed_request_fields(saved, retry).is_ok_and(|v| v.is_empty())
}
pub fn same_create_retry(saved: &Value, retry: &str, params: &Value) -> bool {
    saved["request_json"]
        .as_str()
        .is_some_and(|s| same_create_request(s, retry))
        && retry_matches(saved, params)
}
pub fn refused_retry_detail(saved: &Value, retry: &str, params: &Value) -> String {
    let mut fields = saved["request_json"]
        .as_str()
        .and_then(|s| changed_request_fields(s, retry).ok())
        .unwrap_or_else(|| vec!["request".into()]);
    if !retry_matches(saved, params) {
        fields.push("client_env".into())
    }
    format!(
        "a resumed request_id must carry the same frozen request; changed: {}",
        fields.join(", ")
    )
}

crate::native::inputs::fields! {
    Request {
        route_derived,
    }
}

pub const MAX_NAMES: usize = 256;
pub const MAX_BYTES: usize = 256 * 1024;

crate::native::inputs::required! {
    Request {
        client_env,
    }
    Rules {
        behaviour,
        names,
        prefixes,
    }
    SavedPolicy {
        request_json,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Request {
        client_env ["client_env"],
        model_requested ["model_requested"],
    }
    SentDerived {
        base_url ["base_url"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Committed {
        client_env_json,
        client_env_rules_json,
    }
    Fallback {
        model,
        model_requested,
    }
    SavedRaw {
        route_derived,
    }
}

crate::native::inputs::edits! {
    Fallback {
        pop_model_requested remove ["model_requested"] => null,
        pop_route_derived remove ["route_derived"] => null,
    }
    Request {
        pop_desktop_local remove ["desktop_local"] => null,
        pop_model remove ["model"] => null,
        pop_route_derived remove ["route_derived"] => null,
    }
}
