//! Validated declarations for the five enabled messaging adapters.
pub use crate::gateway::platform_adapter::*;
use crate::gateway::{config::messaging, platform_registry::PlatformEntry, response_filters};
use serde_json::{json, Value};
pub fn is_silent(text: &str, autonomous: bool) -> bool {
    if autonomous {
        response_filters::is_autonomous_silence_response(text)
    } else {
        response_filters::is_intentional_silence_response(text)
    }
}
pub use crate::gateway::response_filters::strip_trailing_silence_marker as strip_silence_marker;

#[derive(Default, Clone)]
pub struct SendPolicy {
    pub media: bool,
    pub captionable: bool,
    pub all_sends: bool,
    pub while_disabled: bool,
    pub max_length: usize,
    pub text_direct: bool,
}
impl SendPolicy {
    pub fn validate(&self) -> Result<(), &'static str> {
        if (self.captionable || self.text_direct) && !self.media && !self.all_sends {
            return Err("media policy required");
        }
        if self.while_disabled && !self.all_sends {
            return Err("all sends required");
        }
        Ok(())
    }
}
pub fn env_name(name: &str) -> bool {
    name.as_bytes().first().is_some_and(u8::is_ascii_uppercase)
        && name
            .bytes()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == b'_')
}
#[derive(Clone, Default)]
pub struct PlatformDashboard {
    pub label: String,
    pub description: String,
    pub docs_url: String,
    pub env_vars: Vec<String>,
}
#[derive(Clone)]
pub struct PlatformTraits {
    pub command_prefix: String,
    pub max_message_length: usize,
    pub display_tier: String,
    pub supports_message_editing: bool,
    pub splits_long_messages: bool,
    pub platform_hint: String,
    pub emoji: String,
    pub pii_safe: bool,
    pub supports_code_blocks: bool,
    pub serial_receive_loop: bool,
    pub thread_reply_anchor: bool,
    pub opus_voice: bool,
    pub serves_profile_prefix: bool,
    pub listen_port: Option<(String, u16)>,
}
impl Default for PlatformTraits {
    fn default() -> Self {
        Self {
            command_prefix: "/".into(),
            max_message_length: 0,
            display_tier: String::new(),
            supports_message_editing: true,
            splits_long_messages: false,
            platform_hint: String::new(),
            emoji: String::new(),
            pii_safe: false,
            supports_code_blocks: false,
            serial_receive_loop: false,
            thread_reply_anchor: false,
            opus_voice: false,
            serves_profile_prefix: false,
            listen_port: None,
        }
    }
}
impl PlatformTraits {
    fn metadata(&self) -> Result<Value, &'static str> {
        if self.command_prefix.trim().is_empty()
            || !matches!(
                self.display_tier.as_str(),
                "" | "high" | "medium" | "low" | "minimal"
            )
        {
            return Err("invalid platform traits");
        }
        Ok(
            json!({"command_prefix":self.command_prefix,"max_message_length":self.max_message_length,
            "display_tier":self.display_tier,"supports_message_editing":self.supports_message_editing,
            "splits_long_messages":self.splits_long_messages,"platform_hint":self.platform_hint,
            "emoji":self.emoji,"pii_safe":self.pii_safe,"thread_reply_anchor":self.thread_reply_anchor,
            "opus_voice":self.opus_voice,"listen_port":self.listen_port,"supports_code_blocks":self.supports_code_blocks,
            "serial_receive_loop":self.serial_receive_loop,"serves_profile_prefix":self.serves_profile_prefix}),
        )
    }
}
pub type StandaloneSend = fn(&Outbound, &PlatformSettings) -> Result<Receipt, String>;
#[derive(Clone)]
pub struct Platform {
    pub entry: PlatformEntry,
    pub dashboard: PlatformDashboard,
    pub traits: PlatformTraits,
    pub send_policy: Option<SendPolicy>,
    pub standalone_send: Option<StandaloneSend>,
}
impl Platform {
    pub fn checked_entry(&self) -> Result<PlatformEntry, &'static str> {
        let mut entry = self.entry.clone();
        if !messaging(&entry.name)
            || entry.label.trim().is_empty()
            || entry.metadata["name"] != entry.name.as_str()
        {
            return Err("invalid platform");
        }
        if !self.dashboard.env_vars.iter().all(|s| env_name(s)) {
            return Err("invalid dashboard env");
        }
        let f = entry.factory.as_mut().ok_or("missing factory")?;
        if f.name != entry.name {
            return Err("factory name mismatch");
        }
        let meta = &entry.metadata;
        for name in [
            "home_channel_env",
            "allowed_users_env",
            "allow_all_env",
            "allow_bots_env",
            "group_allowed_chats_env",
            "dm_policy_env",
            "group_policy_env",
        ] {
            if let Some(v) = meta.get(name) {
                let s = v.as_str().ok_or("invalid env field")?;
                if !s.is_empty() && !env_name(s) {
                    return Err("invalid env name");
                }
                if !s.is_empty() && name.ends_with("_policy_env") && !f.access_policy {
                    return Err("access policy required");
                }
            }
        }
        for key in ["required_env", "env_enable_credentials"] {
            if let Some(list) = meta.get(key) {
                if !list
                    .as_array()
                    .is_some_and(|a| a.iter().all(|v| v.as_str().is_some_and(env_name)))
                {
                    return Err("invalid platform env");
                }
            }
        }
        if !f.access_policy && (f.policy_env.case_insensitive || f.policy_env.wildcard) {
            return Err("access policy required");
        }
        if let Some(policy) = &self.send_policy {
            policy.validate()?;
            if self.standalone_send.is_none()
                || policy.while_disabled && entry.validate_config.is_none()
            {
                return Err("incomplete send policy");
            }
        }
        f.traits = self.traits.metadata()?;
        Ok(entry)
    }
}
pub fn button_data(prefix: &str, payload: &str) -> Result<String, &'static str> {
    if !(4..=16).contains(&prefix.len())
        || !prefix.as_bytes()[0].is_ascii_lowercase()
        || !prefix
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
    {
        return Err("invalid button prefix");
    }
    if payload.len() > 63 - prefix.len() {
        return Err("button data exceeds 64 bytes");
    }
    Ok(format!("{prefix}:{payload}"))
}
pub fn route_key(method: &str, path: &str) -> Result<String, &'static str> {
    if !matches!(method, "GET" | "POST" | "PUT" | "PATCH" | "DELETE") {
        return Err("unsupported HTTP method");
    }
    for segment in path.strip_prefix('/').ok_or("invalid route")?.split('/') {
        if let Some(name) = segment.strip_prefix('{').and_then(|s| s.strip_suffix('}')) {
            if name.is_empty()
                || name.as_bytes()[0].is_ascii_digit()
                || !name
                    .bytes()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_')
            {
                return Err("invalid parameter");
            }
        } else if matches!(segment, "" | "." | "..")
            || !segment
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"._~-".contains(&c))
        {
            return Err("invalid route segment");
        }
    }
    Ok(format!("{method} {path}"))
}

pub fn matches_plugin_adapter_exports(value: &str) -> bool {
    matches!(value, "PluginAdapter" | "CardAdapter")
}

pub const ORDERED_CALLBACK_FIELDS: &[&str] = &[
    "available",
    "create",
    "configured",
    "seed",
    "credential",
    "standalone_send",
    "parse_target",
    "target_ref_syntax",
    "config_connected",
    "binds_port",
    "setup",
];

pub fn matches_gateway_adapter_exports(value: &str) -> bool {
    matches!(
        value,
        "ApprovalCard"
            | "Attachment"
            | "Authorized"
            | "ButtonPress"
            | "ChatInfo"
            | "ClarifyCard"
            | "DeleteTransport"
            | "Dispatch"
            | "EditTransport"
            | "HomeChat"
            | "Inbound"
            | "IntakeAllowed"
            | "Media"
            | "Outbound"
            | "PlatformAdapter"
            | "PlatformSettings"
            | "ProcessingTransport"
            | "Receipt"
            | "ReportFailure"
            | "ReportStatus"
            | "ResumeTransport"
            | "RouteRequest"
            | "RouteResponse"
            | "TypingTransport"
            | "VoiceTransport"
    )
}

crate::native::patterns::compiled!(ENV_NAME_PATTERN, r#"\A(?:[A-Z][A-Z0-9_]*)\z"#);

crate::native::patterns::compiled!(PREFIX_PATTERN, r#"\A(?:[a-z][a-z0-9-]{3,15})\z"#);

crate::native::patterns::compiled!(
    PATH_PATTERN,
    r#"\A(?:(?:/[A-Za-z0-9._~-]+|/\{[a-z_][a-z0-9_]*\})+)\z"#
);

pub const TELEGRAM_DATA_BYTES: usize = 64;
