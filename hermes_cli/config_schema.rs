//! Immutable views of the registered configuration sections.
use super::config_issues::{issue, ConfigIssue};
use serde_json::{json, Value};

pub const SECTIONS: [&str; 5] = ["fallback", "database", "runtime", "session", "attachments"];

#[derive(Clone, Copy, Debug)]
pub enum FieldKind {
    Str,
    Int,
    Float,
    Bool,
    List,
    Map,
}

impl FieldKind {
    pub fn parse(self, value: &Value, strict: bool) -> Option<Value> {
        match self {
            Self::Str if value.is_string() => Some(value.clone()),
            Self::Str if !strict && (value.is_boolean() || value.is_number()) => {
                Some(Value::String(value.to_string()))
            }
            Self::Int if value.is_i64() || value.is_u64() => Some(value.clone()),
            Self::Int if !strict => {
                if let Some(s) = value.as_str() {
                    let s = s.trim_ascii();
                    s.parse::<i64>()
                        .map(Value::from)
                        .ok()
                        .or_else(|| s.parse::<u64>().map(Value::from).ok())
                } else {
                    let f = value.as_f64()?;
                    if f.fract() != 0.0 {
                        return None;
                    }
                    if f >= i64::MIN as f64 && f < -(i64::MIN as f64) {
                        Some(Value::from(f as i64))
                    } else if f >= 0.0 && f < u64::MAX as f64 {
                        Some(Value::from(f as u64))
                    } else {
                        None
                    }
                }
            }
            Self::Float => {
                let f = value
                    .as_f64()
                    .or_else(|| value.as_str()?.trim().parse().ok())?;
                f.is_finite().then(|| Value::from(f))
            }
            Self::Bool => {
                if let Some(v) = value.as_bool() {
                    return Some(Value::Bool(v));
                }
                if let Some(n) = value.as_i64() {
                    return (0..=1).contains(&n).then_some(Value::Bool(n == 1));
                }
                match value.as_str()?.trim().to_ascii_lowercase().as_str() {
                    "true" | "yes" | "on" => Some(Value::Bool(true)),
                    "false" | "no" | "off" => Some(Value::Bool(false)),
                    _ => None,
                }
            }
            Self::List if value.is_array() => Some(value.clone()),
            Self::Map if value.is_object() => Some(value.clone()),
            _ => None,
        }
    }
}

pub fn section_defaults(name: &str) -> Option<Value> {
    Some(match name {
        "fallback" => json!({"min_switch_reset_seconds":0,"on_usage_window":false}),
        "database" => {
            json!({"journal_mode":"wal","wal_autocheckpoint":null,"journal_size_limit":null})
        }
        "runtime" => json!({"nofile_soft_limit":4096,"malloc_arena_max":4,"disk_reserve_mb":16}),
        "session" => json!({"terminal_continue":true}),
        "attachments" => json!({"storage":"amateras-home"}),
        _ => return None,
    })
}

#[derive(Clone, Debug)]
pub struct SectionSchema {
    name: String,
    fields: Value,
    unknown: Value,
    problems: Vec<ConfigIssue>,
}

impl PartialEq for SectionSchema {
    fn eq(&self, other: &Self) -> bool {
        self.name == other.name && self.fields == other.fields && self.unknown == other.unknown
    }
}

fn parse_field(name: &str, key: &str, raw: &Value) -> Result<Value, &'static str> {
    use FieldKind::*;
    match (name, key) {
        ("runtime", _) if raw.is_null() || raw.as_bool() == Some(false) => Ok(Value::Null),
        ("runtime", _) => Int
            .parse(raw, true)
            .filter(Value::is_u64)
            .ok_or("a non-negative integer, false, or null"),
        ("database", "journal_mode") | ("attachments", "storage") => {
            let s = raw.as_str().unwrap_or("").trim().to_ascii_lowercase();
            if name == "database" {
                if !matches!(s.as_str(), "wal" | "delete") {
                    return Err("'wal' or 'delete'");
                }
            } else if !matches!(s.as_str(), "amateras-home" | "workspace") {
                return Err("'amateras-home' or 'workspace'");
            }
            Ok(Value::String(s))
        }
        ("database", _) => Int.parse(raw, false).ok_or("an integer or null"),
        ("fallback", "min_switch_reset_seconds") => Float
            .parse(raw, false)
            .filter(|n| n.as_f64().is_some_and(|v| v >= 0.0))
            .ok_or("a non-negative number"),
        _ => Bool.parse(raw, false).ok_or("true or false"),
    }
}

impl SectionSchema {
    pub fn fields(&self) -> &Value {
        &self.fields
    }
    pub fn unknown(&self) -> &Value {
        &self.unknown
    }
    pub fn problems(&self) -> &[ConfigIssue] {
        &self.problems
    }

    pub fn from_config(name: &str, config: &Value) -> Option<Self> {
        Self::parse(name, &config[name])
    }

    pub fn parse(name: &str, mapping: &Value) -> Option<Self> {
        let mut fields = section_defaults(name)?;
        let mut unknown = json!({});
        let mut problems = Vec::new();
        if let Some(values) = mapping.as_object() {
            for (key, raw) in values {
                let Some(slot) = fields.get_mut(key) else {
                    unknown[key] = raw.clone();
                    continue;
                };
                if raw.is_null() && name != "runtime" {
                    continue;
                }
                match parse_field(name, key, raw) {
                    Ok(v) => *slot = v,
                    Err(expected) => {
                        let action = if name == "runtime" {
                            *slot = Value::Null;
                            "disabling"
                        } else {
                            "using default"
                        };
                        issue(
                            &mut problems,
                            "warning",
                            &format!("{name}.{key} should be {expected}, {action}"),
                            &format!("Set {name}.{key} to {expected} in config.yaml"),
                        );
                    }
                }
            }
        } else if !mapping.is_null() {
            issue(
                &mut problems,
                "warning",
                &format!("{name} should be a YAML mapping, using defaults"),
                &format!("Replace {name} in config.yaml with a YAML mapping"),
            );
        }
        Some(Self {
            name: name.into(),
            fields,
            unknown,
            problems,
        })
    }
}

pub fn validate_registered_sections(config: &Value) -> Vec<ConfigIssue> {
    SECTIONS
        .into_iter()
        .filter_map(|name| SectionSchema::from_config(name, config))
        .flat_map(|section| section.problems)
        .collect()
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    pub struct SchemaProblem {
        path: String,
        expected: String,
        found: serde_json::Value,
        message: String,
        hint: String => "",
        severity: String => "warning",
    }
}

crate::native::records::labels! {
    FieldKind {
        Str => "str",
        Int => "int",
        Float => "float",
        Bool => "bool",
        List => "list",
        Map => "map",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disable_invalid_runtime_fields() {
        let section = SectionSchema::parse(
            "runtime",
            &json!({
                "malloc_arena_max":"4","disk_reserve_mb":false,"nofile_soft_limit":null,"other":[1]
            }),
        )
        .unwrap();
        assert!(section
            .fields()
            .as_object()
            .unwrap()
            .values()
            .all(Value::is_null));
        assert_eq!(section.problems().len(), 1);
        assert_eq!(section.unknown()["other"], json!([1]));
    }

    #[test]
    fn typed_normalization_and_validation() {
        let section = SectionSchema::parse(
            "database",
            &json!({
                "journal_mode":" DELETE ","wal_autocheckpoint":" +12 ","journal_size_limit":1.5
            }),
        )
        .unwrap();
        assert_eq!(section.fields()["journal_mode"], "delete");
        assert_eq!(section.fields()["wal_autocheckpoint"], 12);
        assert_eq!(section.problems().len(), 1);
        let config = json!({"fallback":{"min_switch_reset_seconds":"nan","on_usage_window":"1"},
            "attachments":false,"session":{"terminal_continue":"no"}});
        assert_eq!(validate_registered_sections(&config).len(), 3);
        assert_eq!(FieldKind::Bool.parse(&json!(0), false), Some(json!(false)));
        assert!(FieldKind::Int.parse(&json!(true), false).is_none());
    }
}
