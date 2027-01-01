//! A message handle is bound to one approved conversation for its entire lifetime.
use crate::gateway::{
    plugin_messages::{receipt, resolve, BoundRoute, DeliveryPlan, PostTarget},
    run_plugin_injection::AutomationSink,
    session_events::SessionEvents,
};
use serde_json::{json, Value};
use std::path::Path;

pub const TIMEOUT_S: u64 = 30;

pub trait DeliveryHost {
    /// Check the current activation, profile, session, operation and destination.
    fn authorize(&self, plugin: &str, home: &Path, session: &str, plan: &DeliveryPlan) -> bool;
    fn limit(&self) -> usize;
    fn supports_edit(&self) -> bool;
    fn measure(&self, text: &str) -> usize {
        text.chars().count()
    }
    fn deliver(&mut self, plan: &DeliveryPlan, timeout_s: u64) -> Result<Value, &'static str>;
    fn events(&mut self, session: &str) -> Option<&mut SessionEvents>;
}

pub struct PluginMessage<'a> {
    target: PostTarget,
    plugin: &'a str,
    home: &'a Path,
    session: String,
    id: Option<String>,
    pending: Option<DeliveryPlan>,
    result: Value,
}

pub fn local_nonce<'a>(plugin: &str, id: &'a str) -> Result<&'a str, &'static str> {
    id.strip_prefix(&format!("plugin-message:{plugin}:"))
        .filter(|s| s.len() == 12 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or("not_owned")
}

impl<'a> PluginMessage<'a> {
    pub fn bind(
        plugin: &'a str,
        home: &'a Path,
        key: &str,
        route: &BoundRoute<'_>,
        nonce: &str,
        authority: &impl AutomationSink,
    ) -> Result<Self, &'static str> {
        super::plugin_events::plugin_event_name(plugin, "post")?;
        let target = resolve(key, None, Some(route), home, plugin, nonce, authority)?;
        Ok(Self {
            target,
            plugin,
            home,
            session: route.session_id.into(),
            id: None,
            pending: None,
            result: Value::Null,
        })
    }

    pub fn ok(&self) -> bool {
        self.result["ok"] == true
    }
    pub fn error(&self) -> Option<&str> {
        self.result["error"].as_str()
    }
    pub fn pending(&self) -> bool {
        self.pending.is_some()
    }
    pub fn message_id(&self) -> Option<&str> {
        self.id.as_deref()
    }

    fn settle(&mut self, plan: &DeliveryPlan, raw: &Value) -> Value {
        self.result = receipt(plan, raw);
        if self.ok() {
            if let Some(id) = self.result["message_id"].as_str().filter(|s| !s.is_empty()) {
                self.id = Some(id.into());
            }
        }
        self.result.clone()
    }

    /// A lost receipt keeps this handle blocked until the original operation settles.
    pub fn settle_pending(&mut self, result: &Value) -> Result<Value, &'static str> {
        if result["ambiguous"] == true {
            return Err("outcome_unknown");
        }
        let plan = self.pending.take().ok_or("no_pending_operation")?;
        Ok(self.settle(&plan, result))
    }

    fn send(
        &mut self,
        host: &mut impl DeliveryHost,
        plan: DeliveryPlan,
    ) -> Result<Value, &'static str> {
        if self.pending() {
            return Err("pending");
        }
        if !host.authorize(self.plugin, self.home, &self.session, &plan) {
            return Err("permission_denied");
        }
        let raw = if plan.platform == "local" {
            self.target.publish_local(
                &plan,
                host.events(&self.session).ok_or("gateway_unavailable")?,
            )?
        } else {
            match host.deliver(&plan, TIMEOUT_S) {
                Ok(v) if v["ambiguous"] != true => v,
                Err("not_sent") => return Err("not_sent"),
                _ => {
                    self.pending = Some(plan);
                    self.result = json!({"ok":false,"error":"timeout"});
                    return Ok(self.result.clone());
                }
            }
        };
        if let Some(fallback) = self.target.fallback_after_refusal(&plan, &raw) {
            return self.send(host, fallback);
        }
        Ok(self.settle(&plan, &raw))
    }

    pub fn post(
        &mut self,
        host: &mut impl DeliveryHost,
        text: &str,
    ) -> Result<Value, &'static str> {
        if self.id.is_some() || self.ok() {
            return Err("already_posted");
        }
        let plan = self.target.post(text, host.limit(), |s| host.measure(s));
        self.send(host, plan)
    }

    pub fn edit(
        &mut self,
        host: &mut impl DeliveryHost,
        text: &str,
    ) -> Result<Value, &'static str> {
        if self.id.is_none() && !self.ok() {
            return Err("no_conversation");
        }
        let plan = self.target.edit(
            self.id.as_deref(),
            text,
            host.supports_edit(),
            host.limit(),
            |s| host.measure(s),
        );
        self.send(host, plan)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn edit_bound(
        plugin: &'a str,
        home: &'a Path,
        key: &str,
        route: &BoundRoute<'_>,
        id: &str,
        text: &str,
        authority: &impl AutomationSink,
        host: &mut impl DeliveryHost,
    ) -> Result<Value, &'static str> {
        if id.is_empty() {
            return Err("missing_message_id");
        }
        let nonce = if route.source["platform"] == "local" {
            local_nonce(plugin, id)?
        } else {
            ""
        };
        let mut handle = Self::bind(plugin, home, key, route, nonce, authority)?;
        handle.id = Some(id.to_owned());
        handle.edit(host, text)
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Result {
        detail => "",
        error,
        message_id,
        ok,
    }
}

crate::native::inputs::required! {
    Result {
        message_id,
    }
}

crate::native::inputs::checks! {
    Result {
        has_message_id ["message_id"] truthy,
        has_ok ["ok"] truthy,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_edit_requires_plugin_ownership() {
        let id = "plugin-message:alpha:123456abcdef";
        assert_eq!(local_nonce("alpha", id), Ok("123456abcdef"));
        assert!(local_nonce("beta", id).is_err());
        assert!(local_nonce("alpha", "plugin-message:alpha:z").is_err());
    }
}
