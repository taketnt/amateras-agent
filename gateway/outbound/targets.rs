//! Profile-bound destination resolution without plugin discovery or network access.
use crate::gateway::{
    channel_directory::resolve_channel_name, platform_adapter::HomeChat,
    platform_registry::PlatformRegistry, webhook_targets::is_known_platform,
};
use crate::plugins::platforms::slack::send_targets::parse_send_target;
use serde_json::Value;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub platform: String,
    pub chat_id: String,
    pub thread_id: Option<String>,
}
impl Target {
    pub fn label(&self) -> String {
        let mut label = format!("{}:{}", self.platform, self.chat_id);
        if let Some(t) = &self.thread_id {
            label.push(':');
            label.push_str(t);
        }
        label
    }
}

pub type Parsed = (String, Option<String>);
pub trait TargetSyntax {
    fn parse(&self, platform: &str, reference: &str) -> Result<Option<Parsed>, String>;
    fn validate(&self, target: &Target) -> Result<(), String>;
    fn accepts_unresolved(&self, _platform: &str) -> bool {
        false
    }
}

pub struct Resolver<'a> {
    pub profile: &'a str,
    pub registry: &'a PlatformRegistry,
    pub directory: &'a Value,
    pub syntax: &'a dyn TargetSyntax,
}

fn valid(value: &str) -> bool {
    !value.trim().is_empty() && !value.contains(char::is_control)
}

impl Resolver<'_> {
    fn check(&self, platform: &str) -> Result<(), String> {
        if !valid(self.profile)
            || !is_known_platform(platform)
            || self.registry.get(Some(self.profile), platform).is_none()
        {
            return Err("Unknown or unregistered platform".into());
        }
        Ok(())
    }
    pub fn validated_target(
        &self,
        platform: &str,
        (chat_id, thread_id): Parsed,
    ) -> Result<Target, String> {
        self.check(platform)?;
        if !valid(&chat_id) || thread_id.as_deref().is_some_and(|s| !valid(s)) {
            return Err("Invalid chat or thread identifier".into());
        }
        let target = Target {
            platform: platform.into(),
            chat_id,
            thread_id,
        };
        self.syntax
            .validate(&target)
            .map_err(|_| format!("Invalid target on {platform}"))?;
        Ok(target)
    }
    fn parse(&self, platform: &str, reference: &str) -> Result<Option<Parsed>, String> {
        if let Some(p) = self
            .syntax
            .parse(platform, reference)
            .map_err(|_| format!("Target parser failed for {platform}"))?
        {
            return Ok(Some(p));
        }
        if platform == "slack" {
            if let Some((id, thread)) = parse_send_target(reference) {
                return Ok(Some((id, thread.map(str::to_owned))));
            }
        }
        let digits = reference.strip_prefix('-').unwrap_or(reference);
        Ok(
            (!digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()))
                .then(|| (reference.to_owned(), None)),
        )
    }
    pub fn resolve_send_target(
        &self,
        platform: &str,
        reference: &str,
        pass_unresolved: bool,
    ) -> Result<Target, String> {
        self.check(platform)?;
        if !valid(reference) {
            return Err("Missing destination".into());
        }
        let raw = reference.trim();
        let pair = if let Some(p) = self.parse(platform, raw)? {
            p
        } else if let Some(id) = resolve_channel_name(self.directory, platform, raw) {
            self.parse(platform, id)?
                .unwrap_or_else(|| (id.to_owned(), None))
        } else if pass_unresolved && self.syntax.accepts_unresolved(platform) {
            (raw.into(), None)
        } else {
            return Err(format!("Could not resolve destination on {platform}"));
        };
        self.validated_target(platform, pair)
    }
    pub fn resolve_tool_target(
        &self,
        raw: &str,
        home: Option<&HomeChat>,
    ) -> Result<(Target, bool), String> {
        if !valid(raw) {
            return Err("Missing target".into());
        }
        if let Some((platform, reference)) = raw.split_once(':') {
            return self
                .resolve_send_target(&platform.trim().to_ascii_lowercase(), reference, false)
                .map(|target| (target, false));
        }
        let platform = raw.trim().to_ascii_lowercase();
        self.check(&platform)?;
        let h = home.ok_or("Missing home channel")?;
        self.validated_target(&platform, (h.chat_id.clone(), h.thread_id.clone()))
            .map(|t| (t, true))
    }
}

pub fn matches_phone_platforms(value: &str) -> bool {
    matches!(value, "photon" | "signal" | "sms" | "whatsapp")
}

crate::native::patterns::compiled!(E164_TARGET_PATTERN, r#"\A(?:^\s*\+(\d{7,15})\s*$)\z"#);
