//! Session-scoped metadata is explicitly passed to each task. No process-wide environment mutations.
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    sync::atomic::{AtomicBool, Ordering},
};
static ENGAGED: AtomicBool = AtomicBool::new(false);
pub fn engage_session_context() {
    ENGAGED.store(true, Ordering::Release)
}
pub fn session_context_engaged() -> bool {
    ENGAGED.load(Ordering::Acquire)
}
const FIELDS: [&str; 19] = [
    "platform",
    "source",
    "chat_id",
    "chat_type",
    "chat_name",
    "thread_id",
    "user_id",
    "user_id_alt",
    "user_name",
    "scope_id",
    "session_key",
    "session_id",
    "ui_session_id",
    "message_id",
    "profile",
    "cron_session",
    "parent_chat_id",
    "actor_id",
    "actor_name",
];
const CRON_FIELDS: [&str; 3] = [
    "AMATERAS_CRON_AUTO_DELIVER_PLATFORM",
    "AMATERAS_CRON_AUTO_DELIVER_CHAT_ID",
    "AMATERAS_CRON_AUTO_DELIVER_THREAD_ID",
];
pub const NON_MESSAGING_SESSION_SURFACES: [&str; 12] = [
    "",
    "api_server",
    "cli",
    "codex",
    "desktop",
    "gateway",
    "kanban",
    "local",
    "msgraph_webhook",
    "tool",
    "tui",
    "webhook",
];
fn env_key(field: &str) -> String {
    match field {
        "session_id" | "session_key" | "ui_session_id" | "cron_session" => {
            format!("AMATERAS_{}", field.to_ascii_uppercase())
        }
        _ => format!("AMATERAS_SESSION_{}", field.to_ascii_uppercase()),
    }
}
fn field_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        _ => String::new(),
    }
}
pub fn source_route_metadata(source: &Value, metadata: Option<&Value>) -> Option<Value> {
    let mut result = metadata.cloned();
    for name in ["scope_id", "parent_chat_id"] {
        let value = field_text(&source[name]);
        if !value.is_empty() {
            if !result.as_ref().is_some_and(Value::is_object) {
                result = Some(json!({}))
            }
            if let Some(m) = result.as_mut() {
                m[name] = Value::String(value)
            }
        }
    }
    result
}
#[derive(Clone, Default)]
pub struct SessionContext {
    vars: BTreeMap<String, String>,
    event: Value,
    async_delivery: Option<bool>,
    history_delivery: Option<String>,
    cwd: String,
}
impl SessionContext {
    pub fn set_session_vars(&mut self, fields: &Value) {
        engage_session_context();
        for field in FIELDS {
            let key = env_key(field);
            if field == "cron_session" && fields.get(field).is_none() {
                self.vars.remove(&key);
                continue;
            }
            let v = match field {
                "actor_id" if fields[field].is_null() => &fields["user_id"],
                "actor_name" if fields[field].is_null() => &fields["user_name"],
                _ => &fields[field],
            };
            self.vars.insert(key, field_text(v));
        }
        self.async_delivery = Some(fields["async_delivery"].as_bool().unwrap_or(true));
        self.history_delivery = fields["session_history_delivery"]
            .as_str()
            .map(String::from);
        self.cwd = field_text(&fields["cwd"]);
        self.event = fields["turn_event"].clone();
    }
    pub fn set_cron_delivery(&mut self, platform: &str, chat_id: &str, thread_id: &str) {
        for (name, value) in CRON_FIELDS.into_iter().zip([platform, chat_id, thread_id]) {
            self.vars.insert(name.into(), value.into());
        }
    }
    pub fn clear_session_vars(&mut self) {
        for field in FIELDS {
            self.vars.insert(env_key(field), String::new());
        }
        self.event = Value::Null;
        self.async_delivery = None;
        self.history_delivery = None;
        self.cwd.clear()
    }
    pub fn reset_session_vars(&mut self) {
        *self = Self::default()
    }
    pub fn set_current_session_id(&mut self, id: &str) {
        self.vars.insert(env_key("session_id"), id.into());
    }
    pub fn scoped_current_session_id(&self, id: Option<&str>) -> Self {
        let mut local = self.clone();
        if let Some(id) = id {
            local.set_current_session_id(id)
        }
        local
    }
    pub fn scoped_session_key(&self, key: &str) -> Self {
        let mut local = self.clone();
        local.vars.insert(env_key("session_key"), key.into());
        local
    }
    pub fn scoped_turn_actor(&self, event: &Value) -> Self {
        let mut local = self.clone();
        let actor = if event["user_id"].is_null() {
            &event["source"]
        } else {
            event
        };
        local
            .vars
            .insert(env_key("actor_id"), field_text(&actor["user_id"]));
        local
            .vars
            .insert(env_key("actor_name"), field_text(&actor["user_name"]));
        local.event = event.clone();
        local
    }
    pub fn mask_session_context(&self) -> Self {
        engage_session_context();
        let mut local = self.clone();
        for field in FIELDS {
            if field != "profile" {
                local.vars.insert(env_key(field), String::new());
            }
        }
        local.set_cron_delivery("", "", "");
        local.event = Value::Null;
        local
    }
    fn bound(&self, name: &str) -> Option<&str> {
        if matches!(
            name,
            "AMATERAS_SESSION_ACTOR_ID" | "AMATERAS_SESSION_ACTOR_NAME"
        ) && self.event["user_id"] == ""
        {
            return Some("");
        }
        self.vars.get(name).map(String::as_str)
    }
    pub fn get_session_env<'a>(&'a self, name: &str, host: &'a Value, default: &'a str) -> &'a str {
        self.bound(name)
            .or_else(|| host[name].as_str())
            .unwrap_or(default)
    }
    pub fn bound_session_env(&self, name: &str) -> &str {
        self.bound(name).unwrap_or("")
    }
    pub fn bound_session_key(&self) -> &str {
        self.bound_session_env("AMATERAS_SESSION_KEY")
    }
    pub fn bound_turn_origin(&self) -> Option<&str> {
        self.event["turn_origin"].as_str()
    }
    pub fn bound_turn_client(&self) -> Option<&Value> {
        self.event.get("turn_client").filter(|v| v.is_object())
    }
    pub fn bound_webhook_delivery_platforms(&self) -> Option<Vec<&str>> {
        self.event["webhook_delivery_platforms"]
            .as_array()?
            .iter()
            .map(Value::as_str)
            .collect()
    }
    pub fn cwd(&self) -> &str {
        &self.cwd
    }
    pub fn session_is_messaging_surface(&self, host: &Value) -> bool {
        let platform = host["AMATERAS_PLATFORM"]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| self.get_session_env("AMATERAS_SESSION_PLATFORM", host, ""));
        [
            platform,
            self.get_session_env("AMATERAS_SESSION_SOURCE", host, ""),
        ]
        .into_iter()
        .any(|s| !NON_MESSAGING_SESSION_SURFACES.contains(&s.trim().to_ascii_lowercase().as_str()))
    }
    pub fn declare_stateless_channel(&mut self) {
        self.async_delivery = Some(false)
    }
    pub fn async_delivery_supported(&self, host: &Value, worker: bool) -> bool {
        !worker
            && host["AMATERAS_KANBAN_TASK"]
                .as_str()
                .is_none_or(str::is_empty)
            && self.async_delivery.unwrap_or(true)
    }
    pub fn session_history_delivery_supported(&self) -> bool {
        self.history_delivery.as_deref() == Some("1")
    }
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[
        Input::new("AMATERAS_KANBAN_TASK", InputType::Text, None),
        Input::new("AMATERAS_PLATFORM", InputType::Text, None),
    ]
};
