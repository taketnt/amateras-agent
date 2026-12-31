//! Egress validation against the selected profile's trusted local routing evidence.
use crate::gateway::{outbound::targets::Target, webhook_targets::is_known_platform};
use serde_json::Value;
use std::collections::BTreeSet;
pub const EGRESS_DECLINE_CODE: &str = "egress_declined";
pub const EGRESS_DECLINE_MARKER: &str = "egress declined:";

pub fn is_egress_decline(result: &Value) -> bool {
    result.is_object()
        && result["success"] != true
        && result["ambiguous"] != true
        && (result["code"] == EGRESS_DECLINE_CODE
            || result["error"]
                .as_str()
                .is_some_and(|s| s.to_ascii_lowercase().contains(EGRESS_DECLINE_MARKER)))
}
pub fn declined_send(result: &Value) -> bool {
    if result["success"] == true || result["uncertain"] == true || result["ambiguous"] == true {
        return false;
    }
    if result["raw_response"].is_object() {
        return is_egress_decline(&result["raw_response"]);
    }
    !result["error"]
        .as_str()
        .unwrap_or("")
        .to_ascii_lowercase()
        .contains("ack lost")
        && is_egress_decline(result)
}

pub struct AttestedTargets {
    pub(super) profile: String,
    pub(super) platform: String,
    pub(super) scope: String,
    chats: BTreeSet<String>,
    threads: BTreeSet<(String, String)>,
}
pub(super) fn valid(s: &str) -> bool {
    !s.is_empty() && s.trim() == s && s != "*" && !s.contains(char::is_control)
}
impl AttestedTargets {
    /// Input rows must be from the owner's trusted inventory, never a message body.
    pub fn from_inventory(
        profile: &str,
        platform: &str,
        scope: &str,
        home: Option<&str>,
        directory: &Value,
        sessions: &[Value],
    ) -> Result<Self, &'static str> {
        if !valid(profile) || !valid(scope) || !is_known_platform(platform) {
            return Err("invalid relay scope");
        }
        let mut out = Self {
            profile: profile.into(),
            platform: platform.into(),
            scope: scope.into(),
            chats: BTreeSet::new(),
            threads: BTreeSet::new(),
        };
        if let Some(id) = home.filter(|s| valid(s)) {
            out.chats.insert(id.into());
        }
        for row in directory["platforms"][platform]
            .as_array()
            .into_iter()
            .flatten()
            .chain(sessions)
        {
            if row.get("scope_id").is_some_and(|v| v != scope)
                || row.get("platform").is_some_and(|v| v != platform)
                || row.get("profile").is_some_and(|v| v != profile)
            {
                continue;
            }
            let Some(raw) = row["chat_id"]
                .as_str()
                .or_else(|| row["id"].as_str())
                .filter(|s| valid(s))
            else {
                continue;
            };
            let mut chat = raw;
            if let Some(thread) = row["thread_id"].as_str().filter(|s| valid(s)) {
                if row["chat_id"].is_null() {
                    chat = raw.strip_suffix(&format!(":{thread}")).unwrap_or(raw);
                }
                if !valid(chat) {
                    continue;
                }
                out.threads.insert((chat.into(), thread.into()));
            }
            out.chats.insert(chat.into());
        }
        Ok(out)
    }
    pub fn authorize_relay_target(
        &self,
        profile: &str,
        scope: &str,
        target: &Target,
    ) -> Result<(), &'static str> {
        if self.profile != profile
            || self.scope != scope
            || self.platform != target.platform
            || !self.chats.contains(&target.chat_id)
        {
            return Err("egress declined: unattested destination");
        }
        if let Some(t) = &target.thread_id {
            if t != &target.chat_id && !self.threads.contains(&(target.chat_id.clone(), t.clone()))
            {
                return Err("egress declined: unattested thread");
            }
        }
        Ok(())
    }
}

crate::native::failure::named! {
    RelayRouteUnknown: ["RuntimeError", "Exception"],
}
