//! Bind posts to a trusted session route. The caller explicitly authorizes each delivery plan.
use super::{
    platform_registry::core_ships_platform, run_plugin_injection::AutomationSink,
    session_events::SessionEvents,
};
use serde_json::{json, Value};
use std::path::Path;
pub struct BoundRoute<'a> {
    pub session_key: &'a str,
    pub session_id: &'a str,
    pub home: &'a Path,
    pub source: &'a Value,
    pub live_local: bool,
    pub adapter_available: bool,
}
pub struct PostTarget {
    pub(super) key: String,
    pub(super) sid: String,
    pub(super) plugin: String,
    pub(super) platform: String,
    pub(super) chat: String,
    pub(super) private: bool,
    pub(super) home: std::path::PathBuf,
    metadata: Value,
    notice_key: String,
}
pub fn bind_live_source<T>(route: &BoundRoute<'_>, run: impl FnOnce(&BoundRoute<'_>) -> T) -> T {
    run(route)
}
pub fn resolve(
    key: &str,
    entry: Option<&BoundRoute<'_>>,
    bound: Option<&BoundRoute<'_>>,
    home: &Path,
    plugin: &str,
    nonce: &str,
    authority: &impl AutomationSink,
) -> Result<PostTarget, &'static str> {
    let route = entry.or(bound).ok_or("no_conversation")?;
    if key.is_empty()
        || route.session_key != key
        || home != route.home
        || !home.is_absolute()
        || route.session_id.is_empty()
        || plugin.is_empty()
    {
        return Err("no_conversation");
    }
    authority
        .authorize_plugin(home, plugin, route.session_id)
        .map_err(|_| "no_conversation")?;
    let source = route.source;
    if source["profile_route_rejected"] == true || source["delivered_via_upstream_relay"] == true {
        return Err("no_conversation");
    }
    let platform = source["platform"].as_str().ok_or("no_conversation")?;
    let chat = match &source["chat_id"] {
        Value::String(v) if !v.trim().is_empty() => v.clone(),
        Value::Number(n) => n.to_string(),
        _ => return Err("no_conversation"),
    };
    let notice_key = if platform == "local" {
        if !route.live_local || nonce.len() != 12 || !nonce.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("no_conversation");
        }
        format!("plugin-message:{plugin}:{nonce}")
    } else {
        if platform == "api_server" || !core_ships_platform(platform) {
            return Err("no_conversation");
        }
        if !route.adapter_available {
            return Err("adapter_unavailable");
        }
        String::new()
    };
    let mut metadata = json!({});
    for key in ["thread_id", "scope_id", "profile"] {
        if let Some(v) = source.get(key).filter(|v| v.is_string() || v.is_number()) {
            metadata[key] = v.clone()
        }
    }
    Ok(PostTarget {
        key: key.into(),
        sid: route.session_id.into(),
        plugin: plugin.into(),
        platform: platform.into(),
        chat,
        private: platform == "local" || source["chat_type"] == "dm",
        home: home.to_owned(),
        metadata,
        notice_key,
    })
}
pub fn fit(text: &str, limit: usize, measure: impl Fn(&str) -> usize) -> String {
    if limit == 0 || measure(text) <= limit {
        return text.into();
    }
    if measure("…") > limit {
        return String::new();
    }
    let mut chars: Vec<_> = text.char_indices().map(|(i, _)| i).collect();
    chars.push(text.len());
    let mut size = chars.len() - 1;
    while size > 0 {
        let candidate = format!("{}…", &text[..chars[size]]);
        let measured = measure(&candidate);
        if measured <= limit {
            return candidate;
        }
        size = size.saturating_sub(measured - limit)
    }
    "…".into()
}
pub struct DeliveryPlan {
    pub platform: String,
    pub chat_id: String,
    pub payload: Value,
    pub operation: &'static str,
    pub fallback: bool,
    pub editing: bool,
    session: String,
    plugin: String,
}
impl PostTarget {
    pub fn post(&self, text: &str, limit: usize, measure: impl Fn(&str) -> usize) -> DeliveryPlan {
        self.plan(text, None, false, false, limit, measure)
    }
    pub fn edit(
        &self,
        id: Option<&str>,
        text: &str,
        supports_edit: bool,
        limit: usize,
        measure: impl Fn(&str) -> usize,
    ) -> DeliveryPlan {
        self.plan(text, id, true, supports_edit, limit, measure)
    }
    fn plan(
        &self,
        text: &str,
        id: Option<&str>,
        editing: bool,
        supports_edit: bool,
        limit: usize,
        measure: impl Fn(&str) -> usize,
    ) -> DeliveryPlan {
        let (operation, payload, fallback) = if self.platform == "local" {
            (
                "notification.show",
                json!({"text":text,"level":"info","kind":"sticky","key":self.notice_key,"id":self.notice_key}),
                false,
            )
        } else {
            let fitted = fit(text, limit, measure);
            if let Some(id) = id.filter(|id| editing && supports_edit && !id.is_empty()) {
                ("edit", json!({"text":fitted,"message_id":id}), false)
            } else {
                let mut metadata = self.metadata.clone();
                metadata["_interim_send"] = json!(true);
                ("send", json!({"text":fitted,"metadata":metadata}), editing)
            }
        };
        DeliveryPlan {
            operation,
            payload,
            fallback,
            editing,
            platform: self.platform.clone(),
            chat_id: self.chat.clone(),
            session: self.sid.clone(),
            plugin: self.plugin.clone(),
        }
    }
    pub fn fallback_after_refusal(
        &self,
        plan: &DeliveryPlan,
        receipt: &Value,
    ) -> Option<DeliveryPlan> {
        if plan.operation != "edit"
            || plan.session != self.sid
            || plan.plugin != self.plugin
            || plan.chat_id != self.chat
            || plan.platform != self.platform
            || receipt["success"] != false
            || receipt["ambiguous"] == true
            || receipt["raw_response"]["partial_overflow"] == true
        {
            return None;
        }
        Some(self.edit(None, plan.payload["text"].as_str()?, false, 0, str::len))
    }
    pub fn publish_local(
        &self,
        plan: &DeliveryPlan,
        events: &mut SessionEvents,
    ) -> Result<Value, &'static str> {
        if self.platform != "local"
            || plan.operation != "notification.show"
            || plan.session != self.sid
            || plan.plugin != self.plugin
            || plan.payload["key"] != self.notice_key
            || plan.chat_id != self.chat
        {
            return Err("no_conversation");
        }
        events.publish(&self.chat, &plan.payload, "notification.show", &Value::Null)
    }
}
pub fn receipt(plan: &DeliveryPlan, result: &Value) -> Value {
    let local = plan.operation == "notification.show";
    if !local && result["success"] != true {
        return json!({"ok":false,"error":if plan.operation=="edit"{"edit_failed"}else{"send_failed"}});
    }
    let id = if local {
        &plan.payload["key"]
    } else if !result["message_id"].is_null() {
        &result["message_id"]
    } else {
        &plan.payload["message_id"]
    };
    let mut reply = json!({"ok":true,"message_id":match id{Value::Number(n)=>Some(n.to_string()),Value::String(s)=>Some(s.clone()),_=>None}});
    if local {
        reply["delivered"] = json!(result["delivered"] == true)
    }
    if plan.editing {
        reply["edited"] = json!(!plan.fallback)
    }
    if plan.fallback {
        reply["fallback"] = json!(true)
    }
    reply
}

crate::native::inputs::fields! {
    @module result_inputs;
    Result {
        edited => false,
        error,
        message_id,
        ok,
    }
}
