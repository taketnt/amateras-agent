//! Aggregate only fixed labels or caller-approved logger names.
use regex_lite::Regex;
use serde_json::{json, Value};
use std::{collections::BTreeMap, sync::LazyLock};
pub fn log_counts(log: &str, known: &[&str]) -> Value {
    static RECORD: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^\d{4}-\d{2}-\d{2}[ T][\d:,.]+\s+(WARNING|ERROR|CRITICAL)(?: \[[^\]]*\])?\s+([A-Za-z_][\w.]{0,80}):").expect("log record")
    });
    static CODE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)\b(?:HTTP|status(?:_code)?|error code)[\s:=]+([1-5]\d\d)\b")
            .expect("HTTP code")
    });
    let mut levels = BTreeMap::new();
    let mut loggers = BTreeMap::new();
    let mut codes = BTreeMap::new();
    for line in log.lines() {
        let Some(m) = RECORD.captures(line) else {
            continue;
        };
        *levels.entry(m[1].to_owned()).or_insert(0usize) += 1;
        let label = if known.contains(&&m[2]) {
            &m[2]
        } else {
            "(other)"
        };
        *loggers.entry(label.to_owned()).or_insert(0usize) += 1;
        if let Some(code) = CODE.captures(&line[m.get(0).unwrap().end()..]) {
            *codes.entry(code[1].to_owned()).or_insert(0usize) += 1;
        }
    }
    json!({"levels":levels,"loggers":loggers,"http_status":codes})
}
/// The schema must be a trusted defaults object, never a user's config.
pub fn config_shape(config: &Value, schema: &Value) -> Value {
    fn shape(v: &Value, s: &Value, depth: usize) -> Value {
        match v {
            Value::Object(map) => {
                let mut fields = serde_json::Map::new();
                if depth < 2 {
                    for (key, default) in s.as_object().into_iter().flatten() {
                        if let Some(child) = map.get(key) {
                            fields.insert(key.clone(), shape(child, default, depth + 1));
                        }
                    }
                }
                json!({"size":map.len(),"fields":fields})
            }
            Value::Array(a) => json!({"items":a.len()}),
            Value::String(_) => json!("string"),
            Value::Number(_) => json!("number"),
            Value::Bool(_) => json!("bool"),
            Value::Null => Value::Null,
        }
    }
    shape(config, schema, 0)
}

crate::hermes_cli::config::readers! {
    RawConfig {
        toolsets,
    }
}

pub const MAX_SHAPE_DEPTH: usize = 2;

crate::native::inputs::fields! {
    @module option_inputs;
    RawConfig {
        toolsets,
    }
}
