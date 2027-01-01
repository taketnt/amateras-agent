//! Normalize authored fields before creating or updating a scheduled job.
use serde_json::Value;
pub const TOOLSETS_DEFAULTED: &str = "enabled_toolsets_defaulted";

pub(super) fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}
pub(super) fn value_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => "None".into(),
        Value::Bool(true) => "True".into(),
        Value::Bool(false) => "False".into(),
        _ => v.to_string(),
    }
}

pub fn normalize_job_optional_text(value: &Value, strip_trailing_slash: bool) -> Option<String> {
    let s = value.as_str()?.trim();
    let s = if strip_trailing_slash {
        s.trim_end_matches('/')
    } else {
        s
    };
    (!s.is_empty()).then(|| s.into())
}
pub fn normalize_base_url(value: &Value) -> Option<String> {
    normalize_job_optional_text(value, true)
}
pub fn normalize_str_list(items: &[Value]) -> Option<Vec<String>> {
    let values = items
        .iter()
        .map(|v| value_text(v).trim().to_owned())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>();
    (!values.is_empty()).then_some(values)
}
pub fn normalize_context_from(value: &Value) -> Option<Vec<String>> {
    match value {
        Value::String(_) => normalize_str_list(std::slice::from_ref(value)),
        Value::Array(v) => normalize_str_list(v),
        _ => None,
    }
}
pub fn normalize_enabled_toolsets(value: &Value) -> Result<Option<Vec<String>>, &'static str> {
    match value {
        Value::Null => Ok(None),
        Value::Array(v) => Ok(Some(normalize_str_list(v).unwrap_or_default())),
        _ => Err("enabled_toolsets must be a list of toolset names (or [] for none)."),
    }
}

pub fn drop_default_mark_on_tool_edit(job: &Value, updated: &mut Value) {
    let sorted = |v: &Value| {
        let mut items = v["enabled_toolsets"]
            .as_array()
            .into_iter()
            .flatten()
            .map(Value::to_string)
            .collect::<Vec<_>>();
        items.sort_unstable();
        items
    };
    if truthy(&job[TOOLSETS_DEFAULTED]) && sorted(updated) != sorted(job) {
        if let Some(obj) = updated.as_object_mut() {
            obj.remove(TOOLSETS_DEFAULTED);
        }
    }
}
pub fn normalize_failure_deliver(value: &Value) -> Option<String> {
    match value {
        Value::Array(v) => normalize_str_list(v).map(|s| s.join(",")),
        _ => normalize_job_optional_text(value, false),
    }
}
crate::native::inputs::required! {
    Job {
        enabled_toolsets,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Updated {
        enabled_toolsets || [],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn empty_toolset_list_denies_all() {
        assert_eq!(normalize_enabled_toolsets(&json!([])), Ok(Some(vec![])));
        assert_eq!(normalize_enabled_toolsets(&Value::Null), Ok(None));
        assert!(normalize_enabled_toolsets(&json!("tools")).is_err());
        assert_eq!(
            normalize_context_from(&json!(" job ")),
            Some(vec!["job".into()])
        );
        assert_eq!(
            normalize_failure_deliver(&json!([" x ", "", " y"])).as_deref(),
            Some("x,y")
        );
    }
    #[test]
    fn only_explicit_toolset_changes_remove_marker() {
        let job = json!({"enabled_toolsets":["b","a"],"enabled_toolsets_defaulted":true});
        let mut update = job.clone();
        update["enabled_toolsets"] = json!(["a", "b"]);
        drop_default_mark_on_tool_edit(&job, &mut update);
        assert_eq!(update[TOOLSETS_DEFAULTED], true);
        update["enabled_toolsets"] = json!([]);
        drop_default_mark_on_tool_edit(&job, &mut update);
        assert!(update.get(TOOLSETS_DEFAULTED).is_none());
    }
}
