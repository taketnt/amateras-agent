//! Stable, most-specific-first routing for verified adapter identities.
use super::{
    platform_registry::SUPPORTED,
    session_identity::{resolve_identity, RoutingIdentity},
};
use serde_json::Value;
use std::path::PathBuf;
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProfileRoute {
    pub name: String,
    pub platform: String,
    pub profile: String,
    pub enabled: bool,
    pub guild_id: Option<String>,
    pub chat_id: Option<String>,
    pub thread_id: Option<String>,
    pub bot_profile: Option<String>,
    pub user_id: Option<String>,
}
#[derive(Default)]
pub struct RouteSource<'a> {
    pub platform: &'a str,
    pub guild_id: Option<&'a str>,
    pub chat_id: Option<&'a str>,
    pub thread_id: Option<&'a str>,
    pub parent_chat_id: Option<&'a str>,
    pub adapter_profile: Option<&'a str>,
    pub user_id: Option<&'a str>,
}
fn bot_key(name: Option<&str>) -> Option<&str> {
    name.map(str::trim)
        .filter(|s| !s.is_empty() && *s != "default")
}
impl ProfileRoute {
    pub fn specificity(&self) -> u8 {
        2 * u8::from(self.guild_id.is_some())
            + 4 * u8::from(self.chat_id.is_some())
            + 8 * u8::from(self.thread_id.is_some())
            + 16 * u8::from(self.user_id.is_some())
    }
    pub fn matches(&self, s: &RouteSource<'_>) -> bool {
        self.enabled
            && self.platform == s.platform
            && bot_key(self.bot_profile.as_deref()) == bot_key(s.adapter_profile)
            && self
                .user_id
                .as_deref()
                .is_none_or(|v| !v.trim().is_empty() && s.user_id == Some(v))
            && self
                .thread_id
                .as_deref()
                .is_none_or(|v| s.thread_id == Some(v))
            && self
                .chat_id
                .as_deref()
                .is_none_or(|v| s.chat_id == Some(v) || s.parent_chat_id == Some(v))
            && self
                .guild_id
                .as_deref()
                .is_none_or(|v| s.guild_id == Some(v))
    }
    fn parse(row: &Value) -> Option<Self> {
        let platform = row["platform"].as_str()?;
        if platform == "api_server" || !SUPPORTED.contains(&platform) {
            return None;
        }
        let profile = row["profile"].as_str()?.trim().to_ascii_lowercase();
        if profile.len() > 64
            || !profile
                .as_bytes()
                .first()
                .is_some_and(u8::is_ascii_alphanumeric)
            || !profile
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"_-".contains(&c))
            || matches!(
                profile.as_str(),
                "amateras" | "test" | "tmp" | "root" | "sudo"
            )
        {
            return None;
        }
        let field = |key: &str| match row.get(key) {
            None => Some(None),
            Some(Value::Null) if key != "user_id" => Some(None),
            Some(Value::String(s)) if !s.trim().is_empty() => Some(Some(s.clone())),
            Some(Value::Number(n)) if n.is_u64() || n.is_i64() => Some(Some(n.to_string())),
            _ => None,
        };
        let bot = match &row["bot_profile"] {
            Value::Null => None,
            Value::String(s) => bot_key(Some(s)).map(str::to_owned),
            _ => return None,
        };
        Some(Self {
            name: row["name"].as_str().unwrap_or("").into(),
            platform: platform.into(),
            profile,
            enabled: row.get("enabled").map_or(Some(true), Value::as_bool)?,
            guild_id: field("guild_id")?,
            chat_id: field("chat_id")?,
            thread_id: field("thread_id")?,
            user_id: field("user_id")?,
            bot_profile: bot,
        })
    }
}
pub fn parse_profile_routes(raw: &Value) -> Vec<ProfileRoute> {
    let mut routes: Vec<_> = raw
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(ProfileRoute::parse)
        .collect();
    routes.sort_by_key(|r| std::cmp::Reverse(r.specificity()));
    routes
}
pub fn match_profile_route<'a>(
    routes: &'a [ProfileRoute],
    source: &RouteSource<'_>,
) -> Option<&'a ProfileRoute> {
    routes.iter().find(|r| r.matches(source))
}
pub fn resolve_route(
    routes: &[ProfileRoute],
    source: &RouteSource<'_>,
    primary: &str,
    multiplexed: bool,
    lookup: impl Fn(&str) -> Option<PathBuf>,
) -> Result<RoutingIdentity, &'static str> {
    if source.platform == "api_server" || !SUPPORTED.contains(&source.platform) {
        return Err("unsupported platform");
    }
    let target = match_profile_route(routes, source).map(|r| r.profile.as_str());
    if !multiplexed
        && (target.is_some_and(|s| s != primary)
            || source.adapter_profile.is_some_and(|s| s != primary))
    {
        return Err("profile route refused");
    }
    resolve_identity(primary, source.adapter_profile, target, multiplexed, lookup)
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    ProfileRoute {
        name,
        platform,
        profile,
        guild_id => null,
        chat_id => null,
        thread_id => null,
        enabled => true,
        bot_profile => null,
        user_id => null,
    }
}

pub fn matches_whatsapp_identity_platforms(value: &str) -> bool {
    matches!(value, "whatsapp" | "whatsapp_cloud")
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        bot_profile,
        chat_id,
        enabled => true,
        guild_id,
        name => "",
        platform => "",
        profile => "",
        thread_id,
        user_id,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Entry {
        user_id ["user_id"],
    }
}
