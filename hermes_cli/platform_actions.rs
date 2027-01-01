//! Capability and routing checks for plugin actions. Neither of the two
//! upstream verbs has an implementation on the selected platform adapters.
use super::platforms::adopted;
use crate::gateway::{platform_registry::PlatformRegistry, session_context::SessionContext};
use serde_json::{json, Value};

pub const ACTIONS_CONTRACT_VERSION: u8 = 1;
pub const CAPABILITY_ID: &str = "gateway.platform_actions";

pub trait ActionHost {
    fn capability_granted(&self, plugin: &str, capability: &str) -> bool;
    fn active_profile(&self) -> Option<&str>;
    fn registry(&self) -> Option<&PlatformRegistry>;
    fn target_allowed(&self, platform: &str, profile: &str, chat: &str, thread: &str) -> bool;
    fn connected(&self, platform: &str, profile: &str) -> bool;
    fn audit(&self, plugin: &str, verb: &str, platform: &str, error: &str);
}

pub fn turn_message_thread<'a>(
    context: &'a SessionContext,
    platform: &str,
    chat: &str,
    message: &str,
) -> &'a str {
    if context.bound_session_env("AMATERAS_SESSION_MESSAGE_ID") == message
        && context.bound_session_env("AMATERAS_SESSION_CHAT_ID") == chat
        && context.bound_session_env("AMATERAS_SESSION_PLATFORM")
            == platform.trim().to_ascii_lowercase()
    {
        context.bound_session_env("AMATERAS_SESSION_THREAD_ID")
    } else {
        ""
    }
}

pub struct PlatformActions<'a, H: ActionHost> {
    pub plugin_id: &'a str,
    pub host: &'a H,
    pub context: &'a SessionContext,
}

impl<H: ActionHost> PlatformActions<'_, H> {
    fn run(&self, verb: &str, platform: &str, chat: &str, target: &str, text: &str) -> Value {
        let name = platform.trim().to_ascii_lowercase();
        let gate = || -> Result<(), &'static str> {
            if self.plugin_id.trim().is_empty()
                || !self.host.capability_granted(self.plugin_id, CAPABILITY_ID)
            {
                return Err("capability_not_granted");
            }
            if [chat, target, text].iter().any(|v| v.trim().is_empty()) {
                return Err("invalid_argument");
            }
            let registry = self.host.registry().ok_or("gateway_unavailable")?;
            if !adopted(&name) {
                return Err("unknown_platform");
            }
            let profile = self
                .host
                .active_profile()
                .filter(|s| !s.is_empty())
                .ok_or("adapter_not_registered")?;
            let thread = if verb == "add_reaction" {
                turn_message_thread(self.context, &name, chat, target)
            } else {
                target
            };
            if registry.get(Some(profile), &name).is_none()
                || !self.host.target_allowed(&name, profile, chat, thread)
            {
                return Err("adapter_not_registered");
            }
            if !self.host.connected(&name, profile) {
                return Err("adapter_disconnected");
            }
            Ok(())
        };
        let error = gate().err().unwrap_or("unsupported_platform_action");
        self.host.audit(
            self.plugin_id,
            verb,
            if adopted(&name) { &name } else { "unknown" },
            error,
        );
        json!({"ok":false,"error":error})
    }

    pub fn add_reaction(&self, platform: &str, chat: &str, message: &str, emoji: &str) -> Value {
        self.run("add_reaction", platform, chat, message, emoji)
    }

    pub fn set_thread_title(&self, platform: &str, chat: &str, thread: &str, title: &str) -> Value {
        self.run("set_thread_title", platform, chat, thread, title)
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Result {
        error,
        ok,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Required {
        message_id,
        thread_id,
    }
}

crate::native::inputs::assign! {
    Result {
        set_detail ["detail"],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn turn_route_includes_the_message_and_chat() {
        let mut context = SessionContext::default();
        context.set_session_vars(
            &json!({"platform":"slack","chat_id":"c","message_id":"m","thread_id":"t"}),
        );
        assert_eq!(turn_message_thread(&context, "Slack", "c", "m"), "t");
        assert_eq!(turn_message_thread(&context, "slack", "c", "other"), "");
        assert_eq!(turn_message_thread(&context, "teams", "c", "m"), "");
    }
}
