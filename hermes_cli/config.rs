//! Local config commands. Preserve raw references and never expand secrets for display.
use super::{
    config_backend::{read_config_doc, write_changes},
    config_defaults::{default_config, CONFIG_VERSION},
    config_migrations::{plan_migrations, MigrationInputs},
    config_schema::validate_registered_sections,
    config_secret_refs::is_sensitive_key,
    config_set_scalars::{coerce_float, coerce_int, legacy_boolean_word, quoted_bool, scalar_word},
    config_show::show_config,
    config_store::merge_user_config,
    config_value_checks::looks_structured_value,
    subcommands::{_shared::Parsed, config as parser},
};
use serde_json::{json, Value};
use std::path::Path;

pub fn split_key_path(key: &str) -> Result<Vec<String>, String> {
    let mut parts = Vec::new();
    let mut part = String::new();
    let mut chars = key.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\\' if chars.peek() == Some(&'.') => {
                chars.next();
                part.push('.');
            }
            '.' => parts.push(std::mem::take(&mut part)),
            _ => part.push(ch),
        }
    }
    parts.push(part);
    if parts.len() > 96 || parts.iter().any(|p| p.trim().is_empty() || p.trim() != p) {
        return Err("invalid config path".into());
    }
    Ok(parts)
}

fn step(doc: &Value, path: &[String]) -> (String, usize) {
    if let Some(map) = doc.as_object() {
        for n in (2..=path.len()).rev() {
            let name = path[..n].join(".");
            if map.contains_key(&name) {
                return (name, n);
            }
        }
    }
    (path[0].clone(), 1)
}

fn lookup<'a>(mut doc: &'a Value, mut path: &[String]) -> Option<&'a Value> {
    while !path.is_empty() {
        let (name, used) = step(doc, path);
        doc = if let Some(items) = doc.as_array() {
            items.get(name.parse::<usize>().ok()?)?
        } else {
            doc.get(&name)?
        };
        path = &path[used..];
    }
    Some(doc)
}

fn edit(doc: &mut Value, path: &[String], value: Option<Value>) -> Result<(), String> {
    let (name, used) = step(doc, path);
    let rest = &path[used..];
    if let Some(items) = doc.as_array_mut() {
        let i = name.parse::<usize>().map_err(|_| "expected list index")?;
        if i >= items.len() {
            return Err("index outside list".into());
        }
        if !rest.is_empty() {
            return edit(&mut items[i], rest, value);
        }
        if let Some(v) = value {
            items[i] = v;
        } else {
            items.remove(i);
        }
        return Ok(());
    }
    let map = doc.as_object_mut().ok_or("cannot traverse scalar")?;
    if rest.is_empty() {
        if let Some(v) = value {
            map.insert(name, v);
        } else {
            map.remove(&name).ok_or("key not set")?;
        }
    } else {
        if !map.contains_key(&name) {
            if value.is_none() {
                return Err("key not set".into());
            }
            let prefix = format!("{name}.");
            if map.keys().any(|k| k.starts_with(&prefix)) {
                return Err("ambiguous dotted key".into());
            }
            map.insert(name.clone(), json!({}));
        }
        let deleting = value.is_none();
        let child = map.get_mut(&name).ok_or("missing child")?;
        edit(child, rest, value)?;
        if deleting && child.as_object().is_some_and(|m| m.is_empty()) {
            map.remove(&name);
        }
    }
    Ok(())
}

pub fn coerce_config_set_value(key: &str, value: &str, default: &Value) -> Result<Value, String> {
    if default.is_string() && !(key == "model" && looks_structured_value(value)) {
        return Ok(legacy_boolean_word(key, value)
            .map(Value::Bool)
            .unwrap_or_else(|| json!(value)));
    }
    if let Some(word) = scalar_word(value) {
        return Ok(word);
    }
    if default.is_boolean() {
        if let Some(b) = quoted_bool(value.trim()) {
            return Ok(json!(b));
        }
    }
    if let Some(n) = coerce_int(value) {
        return Ok(Value::Number(n));
    }
    if let Some(n) = coerce_float(value) {
        return Ok(json!(n));
    }
    if looks_structured_value(value) {
        return serde_json::from_str(value).map_err(|_| "invalid JSON container".into());
    }
    Ok(json!(value))
}

fn sensitive(key: &str) -> bool {
    key.split('.').any(|name| {
        is_sensitive_key(name)
            || matches!(
                name.to_ascii_lowercase().as_str(),
                "headers" | "env" | "credentials" | "auth" | "secrets" | "cookies" | "proxy"
            )
    })
}

fn safe_display(v: &Value) -> Value {
    match v {
        Value::Object(fields) => Value::Object(
            fields
                .iter()
                .map(|(k, v)| {
                    (
                        k.clone(),
                        if sensitive(k) {
                            json!("***")
                        } else {
                            safe_display(v)
                        },
                    )
                })
                .collect(),
        ),
        Value::Array(items) => Value::Array(items.iter().map(safe_display).collect()),
        _ => v.clone(),
    }
}

pub fn config_command(home: &Path, words: &[&str]) -> Result<String, String> {
    let args = match parser::parse(words)? {
        Parsed::Help(help) => return Ok(help),
        Parsed::Args(args) => args,
    };
    let cmd = args["config_command"].as_str().unwrap_or("show");
    match cmd {
        "path" => return Ok(home.join("config.yaml").display().to_string()),
        "env-path" => return Ok(home.join(".env").display().to_string()),
        "edit" | "migrate" => return Err("interactive configuration is unavailable".into()),
        _ => {}
    }
    let defaults = default_config();
    if cmd == "show" || cmd == "check" {
        let raw = read_config_doc(home)?;
        if cmd == "check" {
            let plan = plan_migrations(&raw, CONFIG_VERSION, &MigrationInputs::default())?;
            let issues = validate_registered_sections(&raw);
            return Ok(format!(
                "registered section issues: {}, migration steps: {:?}, review: {:?}",
                issues.len(),
                plan.changes,
                plan.review
            ));
        }
        return Ok(show_config(&merge_user_config(&defaults, raw)));
    }
    let key = args["key"].as_str().ok_or("config key required")?;
    let parts = split_key_path(key)?;
    if cmd == "get" {
        let raw = read_config_doc(home)?;
        let doc = if args["raw"] == true {
            raw
        } else {
            merge_user_config(&defaults, raw)
        };
        let v = lookup(&doc, &parts).ok_or("config key not found")?;
        let shown = if sensitive(key) {
            json!("***")
        } else {
            safe_display(v)
        };
        if args["json"] != true {
            if let Some(text) = shown.as_str() {
                return Ok(text.to_owned());
            }
        }
        return Ok(shown.to_string());
    }
    if sensitive(key) || key.starts_with('_') || args["force"] == true {
        return Err("key requires a dedicated configuration handler".into());
    }
    let default = lookup(&defaults, &parts).ok_or("unregistered configuration key")?;
    let update = match cmd {
        "set" => {
            let text = args["value"].as_str().ok_or("config value required")?;
            let v = coerce_config_set_value(key, text, default)?;
            if v.is_object()
                || v.is_array()
                || default.is_object()
                || default.is_array()
                || (default.is_boolean() && !v.is_boolean())
                || (default.is_number() && !v.is_number())
            {
                return Err("expected a compatible scalar setting".into());
            }
            Some(v)
        }
        "unset" if !default.is_object() && !default.is_array() => None,
        _ => return Err("unsupported configuration operation".into()),
    };
    write_changes(home, |doc| {
        if lookup(doc, &parts).is_some_and(|v| v.is_object() || v.is_array()) {
            return Err("cannot replace a container".into());
        }
        edit(doc, &parts, update)?;
        if !validate_registered_sections(doc).is_empty() {
            return Err("invalid registered configuration section".into());
        }
        Ok(())
    })?;
    Ok("Updated config.yaml".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn literal_dots_and_indexes_preserve_siblings() {
        let mut v = json!({"models":{"a.1":[{"b":2}], "a.2":3}});
        let key = split_key_path("models.a.1.0.b").unwrap();
        edit(&mut v, &key, Some(json!(4))).unwrap();
        assert_eq!(
            lookup(&v, &split_key_path(r"models.a\.1.0.b").unwrap()),
            Some(&json!(4))
        );
        assert!(edit(
            &mut v,
            &split_key_path("models.a.9.x").unwrap(),
            Some(json!(0))
        )
        .is_err());
        assert_eq!(v["models"]["a.2"], 3);
    }

    #[test]
    fn unset_prunes_only_empty_parents() {
        let mut v = json!({"a":{"b":3}, "c":false});
        edit(&mut v, &split_key_path("a.b").unwrap(), None).unwrap();
        assert_eq!(v, json!({"c":false}));
    }

    #[test]
    fn scalar_coercion_and_masking() {
        assert_eq!(
            coerce_config_set_value("x", "yes", &json!("")).unwrap(),
            "yes"
        );
        assert_eq!(
            coerce_config_set_value("x", "yes", &json!(false)).unwrap(),
            true
        );
        assert_eq!(
            safe_display(&json!([{"api_key":"value"}])),
            json!([{"api_key":"***"}])
        );
    }
}
