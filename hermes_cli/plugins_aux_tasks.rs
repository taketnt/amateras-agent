//! Validate auxiliary task registration without selecting a provider or running a task.
use super::config_defaults_auxiliary::aux;
use serde_json::{json, Map, Value};

pub const BUILTIN_AUX_TASKS: &[&str] = &[
    "vision",
    "compression",
    "approval",
    "mcp",
    "title_generation",
    "review",
    "memory_query_rewrite",
    "tts_audio_tags",
    "voice_chat",
    "triage_specifier",
    "kanban_decomposer",
    "profile_describer",
    "curator",
    "group_router",
];

pub struct Task<'a> {
    pub key: &'a str,
    pub display_name: &'a str,
    pub description: &'a str,
    pub defaults: Option<&'a Map<String, Value>>,
    pub inherit_from: Option<&'a str>,
}

pub fn build_auxiliary_task_entry(
    manifest_name: &str,
    owner_id: &str,
    task: Task<'_>,
    registered: &Map<String, Value>,
    warn: impl FnOnce(&str),
) -> Result<Value, String> {
    let key = task.key;
    if owner_id.is_empty()
        || key.is_empty()
        || !key.chars().all(|c| c.is_alphanumeric() || c == '_')
    {
        return Err(format!(
            "Invalid auxiliary task registration for {manifest_name}"
        ));
    }
    if BUILTIN_AUX_TASKS.contains(&key) {
        return Err(format!(
            "{key} is reserved. Use {manifest_name}_{key} instead"
        ));
    }
    if registered
        .get(key)
        .is_some_and(|row| row["plugin"] != owner_id)
    {
        return Err(format!("{key} is already registered by another plugin"));
    }
    let base = task.inherit_from.filter(|name| {
        *name != key
            && (BUILTIN_AUX_TASKS.contains(name)
                || *name == "background_review"
                || registered.contains_key(*name))
    });
    if base != task.inherit_from {
        warn("Ignoring invalid auxiliary task inheritance");
    }
    let mut overrides = task.defaults.cloned().unwrap_or_default();
    if overrides.get("api_key").is_some_and(|value| value == "") {
        overrides.remove("api_key");
    }
    let settings = Value::Object(overrides);
    if crate::tools::mcp::transport::sensitive_arguments(&settings) {
        return Err("Auxiliary task defaults cannot carry credentials".into());
    }
    let defaults = if base.is_some() {
        settings
    } else {
        aux(json!(60), false, settings.as_object().unwrap().clone())
    };
    Ok(json!({
        "key":key, "display_name":task.display_name, "description":task.description,
        "defaults":defaults, "inherit_from":base, "plugin":owner_id, "plugin_key":owner_id
    }))
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Existing {
        plugin,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ownership_defaults_and_inheritance() {
        let mut registry = Map::new();
        registry.insert("mine".into(), json!({"plugin":"canonical"}));
        let make = |key: &str, owner: &str, base: Option<&str>| {
            build_auxiliary_task_entry(
                "example",
                owner,
                Task {
                    key,
                    display_name: "",
                    description: "",
                    defaults: None,
                    inherit_from: base,
                },
                &registry,
                |_| {},
            )
        };
        assert!(make("mine", "other", None).is_err());
        assert!(make("vision", "canonical", None).is_err());
        assert!(make("x.y", "canonical", None).is_err());
        let row = make("mine", "canonical", Some("mine")).unwrap();
        assert!(row["inherit_from"].is_null());
        assert_eq!(row["defaults"]["timeout"], 60);
        let child = make("new_task", "canonical", Some("background_review")).unwrap();
        assert_eq!(child["defaults"], json!({}));
        assert_eq!(child["plugin_key"], "canonical");
    }
}
