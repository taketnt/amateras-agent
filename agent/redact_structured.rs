use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet};
pub fn omit_base64(text: &str) -> String {
    let mut out = String::new();
    let mut start = 0;
    for (i, c) in text
        .char_indices()
        .chain(std::iter::once((text.len(), '\0')))
    {
        if c.is_ascii_alphanumeric() || matches!(c, '+' | '/' | '=') {
            continue;
        }
        if i - start >= 1024 {
            out.push_str("[base64 omitted]")
        } else {
            out.push_str(&text[start..i])
        }
        if i < text.len() {
            out.push(c);
            start = i + c.len_utf8()
        }
    }
    out
}
pub fn walk(value: &Value, hide: &impl Fn(&str) -> String) -> Value {
    match value {
        Value::String(s) => Value::String(hide(&omit_base64(s))),
        Value::Array(rows) => Value::Array(rows.iter().map(|v| walk(v, hide)).collect()),
        Value::Object(map) => {
            let mut renamed = Vec::with_capacity(map.len());
            let mut reserved = BTreeSet::new();
            for (k, v) in map {
                let name = hide(k);
                if name == *k {
                    reserved.insert(name.clone());
                }
                renamed.push((k, name, v))
            }
            let mut counters: BTreeMap<String, usize> = BTreeMap::new();
            let mut result = Map::new();
            for (key, safe, v) in renamed {
                let mut name = safe.clone();
                if safe != *key {
                    let counter = counters.entry(safe.clone()).or_default();
                    while reserved.contains(&name) {
                        *counter += 1;
                        name = format!("{safe} ({counter})")
                    }
                    reserved.insert(name.clone());
                }
                let secret = super::credential_persistence::secret_key(key)
                    || matches!(
                        key.to_ascii_lowercase().as_str(),
                        "cookie"
                            | "set-cookie"
                            | "proxy-authorization"
                            | "passphrase"
                            | "passwd"
                            | "pwd"
                    );
                let item = if secret && !v.is_null() {
                    Value::String("***".into())
                } else {
                    walk(v, hide)
                };
                result.insert(name, item);
            }
            Value::Object(result)
        }
        _ => value.clone(),
    }
}
