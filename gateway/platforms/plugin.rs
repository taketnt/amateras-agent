//! Profile-bound plugin policy, delivery results and authenticated route matching.
use super::plugin_send::SenderFacts;
use crate::gateway::platform_adapter::{
    dispatch_checked, platform_settings, AdapterFactory, ChatType, Dispatch, Inbound, Outbound,
    Payload, PlatformSettings, Receipt, RouteRequest,
};
use crate::gateway::platform_registry::SUPPORTED;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
pub fn public_metadata(meta: &Value) -> Option<Value> {
    let mut out = json!({});
    for (k, v) in meta.as_object()? {
        let lower = k.to_ascii_lowercase();
        if k != "thread_id"
            && !k.starts_with('_')
            && ![
                "password",
                "token",
                "secret",
                "api_key",
                "authorization",
                "cookie",
            ]
            .iter()
            .any(|key| lower.contains(*key))
            && (v.is_null() || v.is_boolean() || v.is_number() || v.is_string())
        {
            out[k] = v.clone();
        }
    }
    (out != json!({})).then_some(out)
}
pub fn send_result(r: &Receipt) -> Value {
    let id = r
        .message_id
        .as_ref()
        .filter(|s| !s.is_empty())
        .or_else(|| r.delivered_ids.last());
    let success = r.success || !r.is_final;
    let prefix = r.delivered_text.as_deref().unwrap_or("");
    let visible = !r.delivered_ids.is_empty() || !prefix.is_empty() || r.uncertain;
    let mut raw = json!({});
    if !r.delivered_ids.is_empty() {
        raw["delivered_message_ids"] = json!(r.delivered_ids);
    }
    if !success && visible {
        raw["partial_overflow"] = true.into();
        if !prefix.is_empty() {
            raw["delivered_prefix"] = prefix.into();
            raw["delivery_uncertain"] = r.uncertain.into();
        }
    }
    if r.uncertain || !r.is_final || (!success && visible && prefix.is_empty()) {
        raw["delivery_uncertain"] = true.into();
    }
    if r.uncertain {
        raw["ambiguous"] = true.into();
    }
    let resumable = !success
        && visible
        && !r.permanent
        && r.resume_token.as_deref().is_some_and(|s| !s.is_empty());
    if !success && r.permanent {
        raw["permanent"] = true.into();
        if raw["delivery_uncertain"].is_null() {
            raw["delivery_uncertain"] = false.into();
        }
    }
    // Resume tokens stay with the host and are never included in public results.
    let retry_after = if r.permanent {
        None
    } else {
        r.retry_after.or(resumable.then_some(1.0))
    };
    let continuation: Vec<_> = r.delivered_ids.iter().filter(|v| Some(*v) != id).collect();
    json!({"success":success,"message_id":id,
        "error":(!success).then(||r.error.as_deref().unwrap_or("The message was not sent")),
        "retryable":!success && !visible && !r.permanent && (r.retry_after.is_some() || r.never_sent),
        "retry_after":retry_after,"raw_response":(raw!=json!({})).then_some(raw),
        "continuation_message_ids":continuation,"link_fallback":r.link_fallback,"resumable":resumable})
}
pub fn merge_resume(old: &Receipt, mut next: Receipt) -> Option<Receipt> {
    if send_result(old)["resumable"] != true {
        return None;
    }
    let mut ids = Vec::new();
    for id in old
        .delivered_ids
        .iter()
        .chain(old.message_id.iter())
        .chain(next.delivered_ids.iter())
        .chain(next.message_id.iter())
    {
        if !id.is_empty() && !ids.contains(id) {
            ids.push(id.clone());
        }
    }
    if let Some(prefix) = old.delivered_text.as_ref().filter(|s| !s.is_empty()) {
        next.delivered_text = match next.delivered_text.as_deref() {
            Some(s) if !s.is_empty() => Some(format!("{prefix}{s}")),
            _ if next.delivered_ids.is_empty() && next.message_id.is_none() => Some(prefix.clone()),
            _ => None,
        };
    }
    next.delivered_ids = ids;
    next.uncertain |= !next.success && old.uncertain;
    Some(next)
}
pub struct PluginAdapter {
    platform: String,
    settings: PlatformSettings,
    cards: bool,
    own_policy: bool,
    wildcard: bool,
    fold: bool,
    generation: u64,
    connecting: bool,
    connected: bool,
}
pub fn build_adapter(factory: &AdapterFactory, config: &Value) -> Result<PluginAdapter, String> {
    let settings = platform_settings(config);
    if !settings.enabled
        || !SUPPORTED.contains(&factory.name.as_str())
        || factory.name == "api_server"
    {
        return Err("Unsupported or disabled transport".into());
    }
    Ok(PluginAdapter {
        platform: factory.name.clone(),
        settings,
        cards: factory.cards,
        own_policy: factory.access_policy,
        wildcard: factory.policy_env.wildcard,
        fold: factory.policy_env.case_insensitive,
        generation: 0,
        connecting: false,
        connected: false,
    })
}
impl PluginAdapter {
    pub fn platform(&self) -> &str {
        &self.platform
    }
    pub fn begin_connect(&mut self) -> Option<u64> {
        self.connected = false;
        self.connecting = false;
        self.generation = self.generation.checked_add(1)?;
        self.connecting = true;
        Some(self.generation)
    }
    pub fn connected(&mut self, generation: u64) -> bool {
        if !self.connecting || generation == 0 || self.generation != generation {
            return false;
        }
        self.connecting = false;
        self.connected = true;
        true
    }
    pub fn disconnect(&mut self) {
        self.connecting = false;
        self.connected = false;
        self.generation = self.generation.saturating_add(1);
    }
    fn listed(&self, key: &str, target: &str) -> bool {
        let matches = |item: &str| {
            let s = item.trim();
            !s.is_empty()
                && ((self.wildcard && s == "*")
                    || s == target
                    || (self.fold && s.to_lowercase() == target.to_lowercase()))
        };
        match &self.settings.extra()[key] {
            Value::String(s) => s.split(',').any(matches),
            Value::Array(a) => a.iter().any(|v| match v {
                Value::String(s) => matches(s),
                Value::Number(n) => matches(&n.to_string()),
                _ => false,
            }),
            _ => false,
        }
    }
    pub fn receive(
        &self,
        generation: u64,
        host: &dyn Dispatch,
        message: Inbound,
    ) -> Result<(), String> {
        if !self.connected
            || self.generation != generation
            || message.chat_id.trim().is_empty()
            || message.user_id.trim().is_empty()
        {
            return Err("Inactive or invalid inbound".into());
        }
        if self.own_policy {
            let (policy, list, subject) = if message.chat_type == ChatType::Dm {
                ("dm_policy", "allow_from", message.user_id.as_str())
            } else {
                (
                    "group_policy",
                    "group_allow_from",
                    message.acl_chat_id.as_deref().unwrap_or(&message.chat_id),
                )
            };
            let mode = self.settings.extra()[policy]
                .as_str()
                .unwrap_or("pairing")
                .trim()
                .to_ascii_lowercase();
            let allowed = match mode.as_str() {
                "allowlist" => self.listed(list, subject),
                "open" | "pairing" => true, // host authorization still required
                _ => false,
            };
            if !allowed {
                return Err("Denied by platform policy".into());
            }
        }
        dispatch_checked(host, message)
    }
    pub fn prepare(
        &self,
        generation: u64,
        mut item: Outbound,
        meta: &Value,
        facts: &SenderFacts,
    ) -> Result<Outbound, String> {
        if !self.connected || generation != self.generation || item.chat_id.trim().is_empty() {
            return Err("Inactive transport".into());
        }
        if !self.cards
            && matches!(
                &item.payload,
                Some(Payload::Approval(_) | Payload::Clarify(_))
            )
        {
            return Err("Unsupported card".into());
        }
        item.thread_id = meta["thread_id"]
            .as_str()
            .map(str::to_owned)
            .or(item.thread_id);
        item.interim = meta["_interim_send"] == true;
        item.metadata = public_metadata(meta);
        item.origin = facts.origin.clone();
        item.origin_session_id = facts.origin_session_id.clone();
        item.delegated = facts.delegated;
        Ok(item)
    }
}
#[derive(Default)]
pub struct PluginRouteDispatcher {
    generation: u64,
    routes: BTreeMap<(String, String), u64>,
}
fn segment(s: &str) -> bool {
    !s.is_empty()
        && !matches!(s, "." | "..")
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b'.'))
}
fn param(s: &str) -> Option<&str> {
    s.strip_prefix('{')?
        .strip_suffix('}')
        .filter(|v| segment(v))
}
pub enum RouteMatch {
    Native,
    Denied,
    Missing,
    MethodNotAllowed(BTreeSet<String>),
    Plugin(u64),
}
impl PluginRouteDispatcher {
    pub fn mount(&mut self, plugin: &str, method: &str, path: &str) -> Option<u64> {
        if !segment(plugin)
            || !path.starts_with('/')
            || !matches!(
                method,
                "GET" | "POST" | "PATCH" | "PUT" | "DELETE" | "HEAD" | "OPTIONS"
            )
        {
            return None;
        }
        let mut seen = BTreeSet::new();
        for part in path[1..].split('/') {
            if let Some(k) = param(part) {
                if !seen.insert(k) {
                    return None;
                }
            } else if !segment(part) {
                return None;
            }
        }
        self.generation = self.generation.checked_add(1)?;
        self.routes.insert(
            (method.into(), format!("/plugins/{plugin}{path}")),
            self.generation,
        );
        Some(self.generation)
    }
    pub fn retire(&mut self, generation: u64) {
        self.routes.retain(|_, g| *g != generation);
    }
    pub fn resolve(&self, req: &mut RouteRequest, native: bool, authenticated: bool) -> RouteMatch {
        if native || !req.path.starts_with("/plugins/") {
            return RouteMatch::Native;
        }
        req.params.clear();
        if !authenticated {
            return RouteMatch::Denied;
        }
        let parts: Vec<_> = req.path[1..].split('/').collect();
        if !parts.iter().all(|p| segment(p)) {
            return RouteMatch::Missing;
        }
        let mut methods = BTreeSet::new();
        let mut best = None;
        for ((method, path), generation) in &self.routes {
            let pattern: Vec<_> = path[1..].split('/').collect();
            if pattern.len() != parts.len() {
                continue;
            }
            let mut args = BTreeMap::<String, String>::new();
            if !pattern.iter().zip(&parts).all(|(&p, &v)| {
                if let Some(key) = param(p) {
                    args.insert(key.into(), v.into());
                    true
                } else {
                    p == v
                }
            }) {
                continue;
            }
            if method != &req.method {
                methods.insert(method.clone());
                continue;
            }
            let score = (parts.len() - args.len(), *generation);
            if best.is_none_or(|old| score > old) {
                best = Some(score);
                req.params = args;
            }
        }
        match best {
            Some((_, g)) => RouteMatch::Plugin(g),
            None if methods.is_empty() => RouteMatch::Missing,
            _ => RouteMatch::MethodNotAllowed(methods),
        }
    }
}

crate::native::inputs::fields! {
    Extra {
        allow_from,
        dm_policy,
        group_allow_from,
        group_policy,
    }
    Metadata {
        interim_send ["_interim_send"],
        thread_id,
    }
}

pub const RESUME_WAIT_SECS: f64 = 1.0;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Raw {
        ambiguous,
        delivered_prefix,
    }
}

crate::native::inputs::edits! {
    Raw {
        setdefault_delivery_uncertain insert ["delivery_uncertain"] => false,
    }
}

crate::native::inputs::assign! {
    Raw {
        set_ambiguous ["ambiguous"] => true,
        set_delivered_message_ids ["delivered_message_ids"],
        set_delivered_prefix ["delivered_prefix"],
        set_delivery_uncertain ["delivery_uncertain"],
        set_partial_overflow ["partial_overflow"] => true,
        set_permanent ["permanent"] => true,
    }
}
