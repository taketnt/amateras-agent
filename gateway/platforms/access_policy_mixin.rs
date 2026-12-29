//! Own-policy intake never grants execution. Dispatch still checks the host's current ACL.
use crate::gateway::{
    config::messaging,
    platform_adapter::{dispatch_checked, ChatType, Dispatch, Inbound},
    platform_env::PublicEnv,
};
use serde_json::Value;
use std::collections::HashSet;
fn entries(v: &Value) -> Result<HashSet<String>, &'static str> {
    let values = match v {
        Value::Null => vec![],
        Value::String(s) => s.split(',').map(str::to_string).collect(),
        Value::Array(a) => a
            .iter()
            .map(|v| match v {
                Value::String(s) => Ok(s.clone()),
                Value::Number(n) if n.is_u64() => Ok(n.to_string()),
                _ => Err("invalid sender id"),
            })
            .collect::<Result<Vec<_>, _>>()?,
        _ => return Err("invalid access list"),
    };
    Ok(values
        .iter()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .collect())
}
pub struct OwnAccessPolicy {
    prefix: String,
    dm: String,
    group: String,
    allow_from: HashSet<String>,
    group_allow_from: HashSet<String>,
}
impl OwnAccessPolicy {
    pub fn new(platform: &str, extra: &Value) -> Result<Self, &'static str> {
        if !messaging(platform) || !extra.is_object() {
            return Err("missing adapter policy");
        }
        let mode = |k: &str| {
            extra[k]
                .as_str()
                .unwrap_or("disabled")
                .trim()
                .to_lowercase()
        };
        Ok(Self {
            prefix: platform.to_ascii_uppercase(),
            dm: mode("dm_policy"),
            group: mode("group_policy"),
            allow_from: entries(&extra["allow_from"])?,
            group_allow_from: entries(&extra["group_allow_from"])?,
        })
    }
    pub fn open_dm_opted_in(&self, env: &PublicEnv) -> bool {
        [
            "GATEWAY_ALLOW_ALL_USERS".into(),
            format!("{}_ALLOW_ALL_USERS", self.prefix),
        ]
        .iter()
        .any(|name| {
            env.get(name).is_some_and(|v| {
                matches!(v.trim().to_ascii_lowercase().as_str(), "true" | "1" | "yes")
            })
        })
    }
    pub fn is_dm_allowed(&self, sender: &str, env: &PublicEnv) -> bool {
        !sender.trim().is_empty()
            && match self.dm.as_str() {
                "allowlist" => self.allow_from.contains(sender),
                "open" => self.open_dm_opted_in(env),
                _ => false,
            }
    }
    pub fn is_dm_intake_allowed(&self, sender: &str, env: &PublicEnv) -> bool {
        let user = sender.trim();
        !user.is_empty() && (self.dm == "pairing" || self.is_dm_allowed(user, env))
    }
    pub fn is_group_allowed(&self, chat: &str) -> bool {
        !chat.trim().is_empty()
            && (self.group == "open"
                || (self.group == "allowlist" && self.group_allow_from.contains(chat)))
    }
    pub fn dispatch(
        &self,
        host: &dyn Dispatch,
        event: Inbound,
        env: &PublicEnv,
    ) -> Result<(), String> {
        let chat = event.acl_chat_id.as_deref().unwrap_or(&event.chat_id);
        let intake = if event.chat_type == ChatType::Dm {
            self.is_dm_intake_allowed(&event.user_id, env)
        } else {
            self.is_group_allowed(chat)
        };
        if !intake {
            return Err("adapter access denied".into());
        }
        dispatch_checked(host, event)
    }
}
