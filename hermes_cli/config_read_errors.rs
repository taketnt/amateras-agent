//! Track the origin of a profile read through a later write attempt.
use serde_json::{json, Value};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReadOrigin {
    Loaded,
    Empty,
    Failed(String),
}

pub fn section_mapping(config: &Value, key: &str) -> Value {
    config
        .get(key)
        .filter(|v| v.is_object())
        .cloned()
        .unwrap_or_else(|| json!({}))
}

pub fn lost_on_disk_paths(existing: &Value, proposed: &Value) -> Vec<String> {
    fn walk(old: &Value, new: &Value, prefix: &str, paths: &mut Vec<String>) {
        if let Some(map) = old.as_object() {
            for (key, value) in map {
                let path = format!("{prefix}{key}");
                match new.get(key) {
                    Some(next) if value.is_object() && next.is_object() => {
                        walk(value, next, &format!("{path}."), paths);
                    }
                    Some(next) if next == value => {}
                    _ => paths.push(path),
                }
            }
        }
    }
    let mut result = Vec::new();
    walk(existing, proposed, "", &mut result);
    result
}

impl ReadOrigin {
    /// Called under the profile lock with a fresh strict read of the destination.
    pub fn check_save(&self, existing: &Value, proposed: &Value) -> Result<(), String> {
        if matches!(self, Self::Failed(_)) {
            return Err("Refusing to save a fallback after a config read failure".into());
        }
        if !existing.is_object() || !proposed.is_object() {
            return Err("Expected a config mapping".into());
        }
        if *self == Self::Empty {
            let paths = lost_on_disk_paths(existing, proposed);
            if !paths.is_empty() {
                let shown = paths.len().min(12);
                let more = if paths.len() > shown {
                    format!(", +{} more", paths.len() - shown)
                } else {
                    String::new()
                };
                return Err(format!(
                    "config_empty_read_refused: retry to preserve {}{more}",
                    paths[..shown].join(", ")
                ));
            }
        }
        Ok(())
    }

    pub fn mark_saved(&mut self) {
        if *self == Self::Empty {
            *self = Self::Loaded;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn late_fields_are_protected_without_echoing_values() {
        let old = json!({"model":{"api_key":"sensitive"},"stream":false});
        let err = ReadOrigin::Empty
            .check_save(&old, &json!({"model":{},"stream":0}))
            .unwrap_err();
        assert!(err.contains("model.api_key") && err.contains("stream"));
        assert!(!err.contains("sensitive"));
        assert!(ReadOrigin::Empty.check_save(&old, &old).is_ok());
    }

    #[test]
    fn fallback_never_becomes_writable() {
        let mut read = ReadOrigin::Failed("parse".into());
        read.mark_saved();
        assert!(read.check_save(&json!({}), &json!({})).is_err());
    }
}
