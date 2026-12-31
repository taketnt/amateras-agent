//! Authorization for authenticated messaging adapters. All inputs except the message body
//! must come from the host's verified envelope and transport-profile configuration.
use super::{
    bot_loop_guard::BotLoopGuard,
    pairing::PairingStore,
    platform_env::{authz_field, PublicEnv},
    platform_registry::SUPPORTED,
    session_authorities::SessionAuthorities,
    session_identity::RoutingIdentity,
    slash_access::{ids, ChatKind, SlashAccessPolicy},
};
use serde_json::{json, Value};
use std::collections::HashSet;

fn coerce_allow_set(value: &Value) -> Result<HashSet<String>, &'static str> {
    if let Some(raw) = value.as_str().filter(|s| s.trim_start().starts_with('[')) {
        return ids(&serde_json::from_str(raw).map_err(|_| "invalid allowlist")?);
    }
    ids(value)
}
fn allows(set: &HashSet<String>, id: &str) -> bool {
    !id.is_empty() && (set.contains("*") || set.contains(id))
}
fn valid(id: &str) -> bool {
    !id.is_empty() && id.trim() == id && id != "*" && !id.chars().any(char::is_control)
}
fn messaging(name: &str) -> bool {
    SUPPORTED.contains(&name) && name != "api_server"
}
fn truthy(v: &str) -> bool {
    matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes")
}
pub struct Principal<'a> {
    pub chat_id: &'a str,
    pub chat_type: &'a str,
    pub user_id: &'a str,
    pub is_bot: bool,
    pub mentioned: bool,
}
impl Principal<'_> {
    fn group(&self) -> Option<bool> {
        match self.chat_type.trim().to_ascii_lowercase().as_str() {
            "group" | "forum" | "channel" => Some(true),
            "dm" | "direct" | "private" | "personal" | "im" => Some(false),
            _ => None,
        }
    }
}
/// Per-envelope verdicts supplied only by the authenticating adapter.
/// Never deserialize these from an inbound event.
#[derive(Default)]
pub struct AdapterGrants {
    pub role_authorized: bool,
    pub own_dm_verdict: Option<bool>,
    pub own_group_verdict: Option<bool>,
    pub allow_from_covers_groups: bool,
    pub resolved_platform_users: HashSet<String>,
}
pub struct Authorization<'a> {
    pub identity: &'a RoutingIdentity,
    pub platform: &'a str,
    pub env: &'a PublicEnv,
    pub extra: &'a Value,
    pub entry: Option<&'a Value>,
    pub pairing: Option<&'a PairingStore>,
}
impl Authorization<'_> {
    fn field(&self, key: &str) -> Option<Value> {
        authz_field(self.platform, key, self.entry)
    }
    fn variable(&self, key: &str) -> &str {
        self.env.get(key).map(|s| s.trim()).unwrap_or("")
    }
    fn setting(&self, key: &str) -> &str {
        let name = self.field(key);
        name.as_ref()
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(|s| self.variable(s))
            .unwrap_or("")
    }
    fn key(&self, p: &Principal<'_>) -> String {
        json!([self.identity.transport_profile, self.platform, p.chat_id]).to_string()
    }
    fn adapter_scope(
        &self,
        p: &Principal<'_>,
        group: bool,
        g: &AdapterGrants,
    ) -> Result<bool, &'static str> {
        let policy = self.extra[if group { "group_policy" } else { "dm_policy" }]
            .as_str()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        if policy == "disabled" {
            return Ok(false);
        }
        if let Some(verdict) = if group {
            g.own_group_verdict
        } else {
            g.own_dm_verdict
        } {
            return Ok(verdict);
        }
        let field = if group && !g.allow_from_covers_groups {
            "group_allow_from"
        } else {
            "allow_from"
        };
        let mut list = coerce_allow_set(&self.extra[field])?;
        if list.is_empty() && self.field("allowed_users_env").is_some() {
            list = coerce_allow_set(&self.extra["allowed_users"])?;
        }
        if allows(&list, p.user_id) {
            return Ok(true);
        }
        Ok(policy != "allowlist" && truthy(self.variable("GATEWAY_ALLOW_ALL_USERS")))
    }
    fn check(&self, p: &Principal<'_>, grants: &AdapterGrants) -> Result<bool, &'static str> {
        if !messaging(self.platform)
            || !valid(&self.identity.transport_profile)
            || !valid(p.chat_id)
            || !self.extra.is_object()
            || self
                .pairing
                .is_some_and(|s| s.profile() != self.identity.transport_profile.as_str())
        {
            return Ok(false);
        }
        let group = p.group();
        let chats = self.setting("group_allowed_chats_env");
        if group == Some(true)
            && (allows(&coerce_allow_set(&Value::from(chats))?, p.chat_id)
                || allows(
                    &coerce_allow_set(&self.extra["group_allowed_chats"])?,
                    p.chat_id,
                ))
        {
            return Ok(true);
        }
        if !valid(p.user_id) {
            return Ok(false);
        }
        if p.is_bot && self.field("allow_bots_env").is_some() {
            let mode = self.extra["allow_bots"]
                .as_str()
                .unwrap_or_else(|| self.setting("allow_bots_env"))
                .trim()
                .to_ascii_lowercase();
            if mode == "all" || (mode == "mentions" && p.mentioned) {
                return Ok(true);
            }
        }
        if truthy(self.setting("allow_all_env")) || grants.role_authorized {
            return Ok(true);
        }
        if let Some(store) = self.pairing {
            if store
                .is_approved(self.platform, p.user_id)
                .map_err(|_| "pairing unavailable")?
            {
                return Ok(true);
            }
        }
        let local = self.setting("allowed_users_env");
        let global = self.variable("GATEWAY_ALLOWED_USERS");
        if !local.is_empty() || !global.is_empty() || (group == Some(true) && !chats.is_empty()) {
            let mut users = coerce_allow_set(&Value::from(local))?;
            users.extend(coerce_allow_set(&Value::from(global))?);
            if !local.is_empty() {
                users.extend(
                    grants
                        .resolved_platform_users
                        .iter()
                        .filter(|s| valid(s))
                        .cloned(),
                )
            }
            return Ok(allows(&users, p.user_id));
        }
        match group {
            Some(g) => self.adapter_scope(p, g, grants),
            None => {
                Ok(self.adapter_scope(p, false, grants)? && self.adapter_scope(p, true, grants)?)
            }
        }
    }
    pub fn is_user_authorized(
        &self,
        p: &Principal<'_>,
        grants: &AdapterGrants,
        guard: &BotLoopGuard,
        now: f64,
    ) -> bool {
        now.is_finite()
            && self.check(p, grants).unwrap_or(false)
            && (!p.is_bot || !guard.blocked(&self.key(p), now))
    }
    pub fn admit<T>(
        &self,
        authorities: &SessionAuthorities<T>,
        p: &Principal<'_>,
        grants: &AdapterGrants,
        guard: &mut BotLoopGuard,
        text: &str,
        now: f64,
    ) -> (bool, &'static str) {
        if authorities
            .require(&self.identity.authorization_home)
            .is_err()
            || authorities.require(&self.identity.runtime_home).is_err()
        {
            return (false, "profile_unavailable");
        }
        if !self.is_user_authorized(p, grants, guard, now) {
            return (false, "unauthorized");
        }
        let key = self.key(p);
        if p.is_bot {
            let verdict = guard.admit(&key, now);
            if !verdict.0 {
                return verdict;
            }
        }
        guard.chain_admit(&key, p.user_id, text, p.is_bot, now)
    }
    /// Additional command-level check after admission.
    pub fn can_run_command(&self, p: &Principal<'_>, command: &str) -> bool {
        let allowed = |kind| {
            SlashAccessPolicy::from_extra(self.extra, kind)
                .is_ok_and(|policy| policy.can_run(p.user_id, command))
        };
        valid(p.user_id)
            && messaging(self.platform)
            && match p.group() {
                Some(true) => allowed(ChatKind::Group),
                Some(false) => allowed(ChatKind::Direct),
                None => allowed(ChatKind::Direct) && allowed(ChatKind::Group),
            }
    }
    pub fn unauthorized_dm_behavior(&self, default: &str) -> &'static str {
        if !messaging(self.platform) || !self.extra.is_object() {
            return "ignore";
        }
        if let Some(mode) = self.extra["unauthorized_dm_behavior"].as_str() {
            return if mode == "pair" { "pair" } else { "ignore" };
        }
        if default != "pair" {
            return "ignore";
        }
        match self.extra["dm_policy"]
            .as_str()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase()
            .as_str()
        {
            "pairing" => return "pair",
            "disabled" | "allowlist" => return "ignore",
            _ => {}
        }
        if !self.variable("GATEWAY_ALLOWED_USERS").is_empty()
            || (self.field("allowlist_suppresses_pairing") == Some(Value::Bool(true))
                && (!self.setting("allowed_users_env").is_empty()
                    || !self.setting("group_allowed_chats_env").is_empty()))
        {
            "ignore"
        } else {
            "pair"
        }
    }
}

/// Only enabled, shared-bot routes are eligible. The caller supplies the verified
/// turn origin when replying directly to the originating conversation.
pub struct SharedRoute<'a> {
    pub platform: &'a str,
    pub profile: &'a str,
    pub chat_id: &'a str,
    pub thread_id: Option<&'a str>,
}
pub fn shared_bot_target_allowed(
    target: &SharedRoute<'_>,
    routes: &[SharedRoute<'_>],
    origin: Option<&SharedRoute<'_>>,
) -> bool {
    if !messaging(target.platform)
        || !valid(target.chat_id)
        || !valid(target.profile)
        || target.thread_id.is_some_and(|id| !valid(id))
    {
        return false;
    }
    let same_chat =
        |r: &SharedRoute<'_>| r.platform == target.platform && r.chat_id == target.chat_id;
    if target.platform == "google_chat"
        && target.thread_id.is_none()
        && routes
            .iter()
            .any(|r| same_chat(r) && r.thread_id.is_some() && r.profile != target.profile)
    {
        return false;
    }
    if origin.is_some_and(|r| {
        same_chat(r) && r.profile == target.profile && r.thread_id == target.thread_id
    }) {
        return true;
    }
    let mut matched = false;
    for r in routes
        .iter()
        .filter(|r| same_chat(r) && (r.thread_id.is_none() || r.thread_id == target.thread_id))
    {
        if r.profile != target.profile {
            return false;
        }
        matched = true;
    }
    matched
}

crate::hermes_cli::config::readers! {
    GroupCfg {
        allow_from,
    }
}
