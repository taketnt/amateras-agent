//! Explicit, owner-attested relay routing and message planning. No network transport.
use super::{
    __init__::RelayConfig,
    egress::{valid, AttestedTargets},
};
use crate::gateway::{
    outbound::targets::Target,
    platform_adapter::Outbound,
    platforms::base::{truncate_message, utf16_len},
};
use serde_json::{json, Value};
use std::collections::{HashSet, VecDeque};
#[derive(Clone)]
pub struct Descriptor {
    pub max_message_length: usize,
    pub utf16: bool,
    pub reply_in_thread: bool,
    pub top_level_sessions: bool,
    pub unfurl_links: Option<bool>,
    pub unfurl_media: Option<bool>,
}
pub struct RelayAdapter {
    routes: AttestedTargets,
    descriptor: Descriptor,
    ready: bool,
    seen: VecDeque<(String, String)>,
    active: HashSet<(String, String)>,
}
impl RelayAdapter {
    pub fn new(
        config: &RelayConfig,
        routes: AttestedTargets,
        descriptor: Descriptor,
    ) -> Result<Self, &'static str> {
        if !config.fronts_platform(&routes.platform) || descriptor.max_message_length == 0 {
            return Err("unsupported relay");
        }
        Ok(Self {
            routes,
            descriptor,
            ready: false,
            seen: VecDeque::new(),
            active: HashSet::new(),
        })
    }
    pub fn set_ready(&mut self, ready: bool) {
        self.ready = ready;
    }
    pub fn ready_for(&self, profile: &str, platform: &str) -> bool {
        self.ready && self.routes.profile == profile && self.routes.platform == platform
    }
    /// The host authenticates and localizes the event first. Failed admissions may be retried.
    pub fn inbound(
        &mut self,
        event: &mut Value,
        native_dedupe: bool,
        admit: impl FnOnce(&Value) -> Result<bool, &'static str>,
    ) -> Result<bool, &'static str> {
        let source = &event["source"];
        let platform = source["platform"].as_str().ok_or("missing platform")?;
        let profile = source["profile"].as_str().unwrap_or("default");
        if !self.ready_for(profile, platform)
            || source["scope_id"].as_str() != Some(self.routes.scope.as_str())
        {
            return Err("unverified relay scope");
        }
        let chat = source["chat_id"]
            .as_str()
            .filter(|s| valid(s))
            .ok_or("missing chat")?;
        let id = event["message_id"]
            .as_str()
            .or_else(|| source["message_id"].as_str())
            .filter(|s| valid(s));
        let key = id.map(|s| (chat.to_owned(), s.to_owned()));
        if !native_dedupe && key.as_ref().is_some_and(|k| self.active.contains(k)) {
            return Ok(false);
        }
        if platform == "slack"
            && self.descriptor.reply_in_thread
            && self.descriptor.top_level_sessions
            && source["thread_id"].as_str().unwrap_or("").is_empty()
        {
            if let Some((_, message)) = &key {
                event["source"]["thread_id"] = json!(message);
            }
        }
        let accepted = admit(event)?;
        if accepted && !native_dedupe {
            if let Some(key) = key {
                self.active.insert(key.clone());
                self.seen.push_back(key);
                if self.seen.len() > 4096 {
                    if let Some(old) = self.seen.pop_front() {
                        self.active.remove(&old);
                    }
                }
            }
        }
        Ok(accepted)
    }
    pub fn send_for_platform(
        &self,
        profile: &str,
        scope: &str,
        target: &Target,
        text: &str,
        reply_to: Option<&str>,
        direct: bool,
    ) -> Result<Vec<Outbound>, &'static str> {
        if !self.ready_for(profile, &target.platform) {
            return Err("relay transport not connected");
        }
        if text.trim().is_empty() || reply_to.is_some_and(|s| !valid(s)) {
            return Err("invalid relay message");
        }
        let mut dest = target.clone();
        let mut metadata = json!({"scope_id":scope,"profile":profile});
        let mut reply = reply_to;
        if dest.platform == "slack" {
            if direct && !self.descriptor.reply_in_thread && dest.thread_id.is_none() {
                reply = None;
            }
            if dest.thread_id.is_none() {
                dest.thread_id = reply.map(str::to_owned);
            }
            if let Some(v) = self.descriptor.unfurl_links {
                metadata["unfurl_links"] = json!(v);
            }
            if let Some(v) = self.descriptor.unfurl_media {
                metadata["unfurl_media"] = json!(v);
            }
        }
        self.routes.authorize_relay_target(profile, scope, &dest)?;
        if let Some(t) = &dest.thread_id {
            metadata["thread_id"] = json!(t);
        }
        let measure: Option<&dyn Fn(&str) -> usize> = if self.descriptor.utf16 {
            Some(&utf16_len)
        } else {
            None
        };
        let limit = self.descriptor.max_message_length;
        let chunks = truncate_message(text, limit, measure);
        if chunks.is_empty()
            || chunks
                .iter()
                .any(|s| measure.map_or_else(|| s.chars().count(), |f| f(s)) > limit)
        {
            return Err("relay message over limit");
        }
        Ok(chunks
            .into_iter()
            .map(|text| Outbound {
                chat_id: dest.chat_id.clone(),
                text,
                thread_id: dest.thread_id.clone(),
                reply_to: reply.map(str::to_owned),
                metadata: Some(metadata.clone()),
                ..Default::default()
            })
            .collect())
    }
}

crate::native::records::snapshot! {
    pub struct MediaNotDelivered {
        reason: String,
    }
}

pub fn matches_truthy(value: &str) -> bool {
    matches!(value, "1" | "true" | "yes" | "on")
}
