//! Session-local configuration. Pass the scope explicitly across async boundaries.
use serde_json::{Map, Value};
use std::collections::HashSet;

const ROUTE_KEYS: &[&str] = &[
    "provider",
    "model",
    "base_url",
    "api_key",
    "api_mode",
    "key_env",
    "api_key_env",
    "reasoning_effort",
];
type Config = Map<String, Value>;

pub struct AuthoritativeAuxiliaryTask(pub String);
pub fn authoritative_auxiliary_task(task: Option<&str>) -> AuthoritativeAuxiliaryTask {
    AuthoritativeAuxiliaryTask(task.unwrap_or_default().to_owned())
}

pub struct TaskConfig<'a> {
    pub auxiliary: &'a Value,
    /// Registered task entries indexed by task name.
    pub entries: &'a Value,
    pub allow_task_override: &'a dyn Fn(&str) -> bool,
}

fn layer_over_inherited(mut base: Config, user: Config) -> Config {
    let read = |key: &str| user.get(key).and_then(Value::as_str).unwrap_or("").trim();
    let pinned = !matches!(read("provider").to_ascii_lowercase().as_str(), "" | "auto")
        || !read("model").is_empty()
        || !read("base_url").is_empty();
    if pinned {
        base.retain(|k, _| !ROUTE_KEYS.contains(&k.as_str()));
    }
    for (k, v) in user {
        if (v == "" && !(pinned && ROUTE_KEYS.contains(&k.as_str())))
            || (k == "provider" && !pinned)
        {
            continue;
        }
        base.insert(k, v);
    }
    base
}

impl TaskConfig<'_> {
    pub fn session_auxiliary_scope<'b>(&'b self, auxiliary: &'b Value) -> TaskConfig<'b> {
        TaskConfig {
            auxiliary,
            entries: self.entries,
            allow_task_override: self.allow_task_override,
        }
    }

    fn core_rooted(&self, base: &str) -> bool {
        let mut key = base.to_string();
        let mut seen = HashSet::new();
        while let Some(entry) = self.entries.get(&key) {
            if !seen.insert(key.clone()) {
                return false;
            }
            let Some(parent) = entry["inherit_from"].as_str().filter(|s| !s.is_empty()) else {
                return false;
            };
            key = parent.to_owned();
        }
        true
    }

    fn resolve(&self, task: &str, seen: &mut HashSet<String>) -> Config {
        let user = self.auxiliary[task]
            .as_object()
            .cloned()
            .unwrap_or_default();
        let Some(entry) = self.entries.get(task).filter(|v| v.is_object()) else {
            return user;
        };
        if !entry["defaults"].is_null() && !entry["defaults"].is_object() {
            return user;
        }
        let mut defaults = entry["defaults"].as_object().cloned().unwrap_or_default();
        let parent = entry["inherit_from"].as_str().filter(|p| !p.is_empty());
        let Some(parent) = parent.filter(|_| seen.len() < 128 && seen.insert(task.to_owned()))
        else {
            defaults.extend(user);
            return defaults;
        };
        let mut base = self.resolve(parent, seen);
        if self.core_rooted(parent)
            && !entry["plugin"]
                .as_str()
                .is_some_and(self.allow_task_override)
        {
            base.retain(|k, _| {
                !ROUTE_KEYS.contains(&k.as_str()) && k != "extra_body" && k != "fallback_chain"
            });
        }
        base.extend(defaults);
        layer_over_inherited(base, user)
    }

    pub fn get_auxiliary_task_config(&self, task: &str) -> Value {
        if task.is_empty() {
            return Value::Object(Config::new());
        }
        let mut cfg = Value::Object(self.resolve(task, &mut HashSet::new()));
        remove_credential_fields(&mut cfg);
        cfg
    }

    pub fn authoritative_config(&self, task: &AuthoritativeAuxiliaryTask) -> Value {
        let mut cfg = self.get_auxiliary_task_config(&task.0);
        if let Some(map) = cfg.as_object_mut() {
            map.retain(|k, _| !ROUTE_KEYS.contains(&k.as_str()));
        }
        cfg
    }
}

fn remove_credential_fields(v: &mut Value) {
    match v {
        Value::Object(m) => {
            m.retain(|k, _| {
                !matches!(
                    k.trim().to_ascii_lowercase().as_str(),
                    "api_key"
                        | "api_key_env"
                        | "key_env"
                        | "authorization"
                        | "access_token"
                        | "refresh_token"
                        | "x-api-key"
                        | "api-key"
                        | "extra_headers"
                        | "headers"
                )
            });
            for (_, value) in m.iter_mut() {
                remove_credential_fields(value);
            }
        }
        Value::Array(a) => {
            for item in a {
                remove_credential_fields(item);
            }
        }
        _ => {}
    }
}

crate::hermes_cli::config::readers! {
    Config {
        auxiliary => {},
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Config {
        auxiliary => {},
    }
    User {
        base_url || "",
        model || "",
        provider || "",
    }
}

crate::native::inputs::normalized! {
    User {
        base_url_strip ["base_url"] trim true true => "",
        model_strip ["model"] trim true true => "",
        provider_strip_lower ["provider"] trim_lower true true => "",
    }
}
