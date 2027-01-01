//! Explicit per-turn plugin context. Never fall back to another profile's process environment.
use crate::gateway::{platform_registry::core_ships_platform, session_context::SessionContext};
use crate::tools::mcp::transport::sensitive_arguments;
use serde_json::Value;

pub trait Viewers {
    fn logical_owner(&self, session: &str) -> Option<String>;
    fn route(&self, session: &str) -> Option<&str>;
    fn viewers(&self, session: &str) -> Vec<Value>;
    fn active_clients(&self) -> Vec<Value>;
}

fn public_client(v: &Value) -> bool {
    v.is_object() && !sensitive_arguments(v)
}

pub struct PluginSession<'a> {
    pub session: &'a SessionContext,
    pub policy: &'a Value,
    pub delegated: bool,
    pub subprocess: bool,
    pub fork: &'a str,
    pub terminal_cwd: &'a str,
    pub cli_cwd: Option<&'a str>,
}

impl PluginSession<'_> {
    pub fn session_key(&self) -> &str {
        self.session.bound_session_key()
    }

    pub fn session_surface(&self) -> &str {
        self.policy["platform"]
            .as_str()
            .unwrap_or_else(|| self.session.bound_session_env("AMATERAS_SESSION_PLATFORM"))
    }

    pub fn session_source(&self) -> &str {
        self.policy["source"].as_str().unwrap_or("")
    }

    pub fn session_client(&self) -> Option<&Value> {
        self.policy.get("client").filter(|v| public_client(v))
    }

    pub fn in_delegated_child(&self, include_subprocesses: bool) -> bool {
        self.delegated || (include_subprocesses && self.subprocess)
    }

    pub fn fork_origin(&self) -> &str {
        self.fork
    }

    pub fn turn_client(&self) -> Option<&Value> {
        if self.in_delegated_child(true) {
            return None;
        }
        self.session
            .bound_turn_client()
            .filter(|v| public_client(v))
    }

    pub fn turn_origin(&self) -> Option<&str> {
        if self.in_delegated_child(true) || !self.fork.is_empty() {
            return None;
        }
        self.session.bound_turn_origin()
    }

    pub fn webhook_delivery_platforms(&self) -> Option<Vec<&str>> {
        if self.in_delegated_child(true) || !self.fork.is_empty() {
            return None;
        }
        Some(
            self.session
                .bound_webhook_delivery_platforms()?
                .into_iter()
                .filter(|s| core_ships_platform(s) && !s.eq_ignore_ascii_case("api_server"))
                .collect(),
        )
    }

    pub fn session_viewers(&self, authority: &impl Viewers) -> Vec<Value> {
        let route = self.session_key();
        let local = self.session.bound_session_env("AMATERAS_SESSION_PLATFORM") == "local";
        let id = self.session.bound_session_env(if local {
            "AMATERAS_SESSION_CHAT_ID"
        } else {
            "AMATERAS_SESSION_ID"
        });
        if self.in_delegated_child(true) || route.is_empty() || id.is_empty() {
            return vec![];
        }
        let owner = if local {
            Some(id.to_owned())
        } else {
            authority.logical_owner(id)
        };
        let Some(owner) = owner.filter(|s| !s.is_empty() && authority.route(s) == Some(route))
        else {
            return vec![];
        };
        authority
            .viewers(&owner)
            .into_iter()
            .filter(public_client)
            .collect()
    }

    pub fn active_clients(&self, authority: &impl Viewers) -> Vec<Value> {
        if self.in_delegated_child(true) {
            return vec![];
        }
        authority
            .active_clients()
            .into_iter()
            .filter(public_client)
            .collect()
    }

    pub fn session_cwd(&self) -> &str {
        [
            self.session.cwd(),
            self.policy["cwd"].as_str().unwrap_or(""),
            self.terminal_cwd.trim(),
        ]
        .into_iter()
        .find(|s| !s.is_empty())
        .unwrap_or("")
    }

    pub fn context_surface(&self) -> &str {
        if self.cli_cwd.is_some() {
            "cli"
        } else {
            self.session_surface()
        }
    }

    pub fn context_cwd(&self) -> &str {
        self.cli_cwd.unwrap_or_else(|| self.session_cwd())
    }
}

crate::native::inputs::required! {
    Info {
        client,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn child_isolation_and_cli_context() {
        let s = SessionContext::default();
        let p = json!({"platform":"local","source":"cli","cwd":"/profile"});
        let ctx = PluginSession {
            session: &s,
            policy: &p,
            delegated: true,
            subprocess: false,
            fork: "",
            terminal_cwd: "/fallback",
            cli_cwd: Some("/cli"),
        };
        assert_eq!(ctx.context_surface(), "cli");
        assert_eq!(ctx.session_cwd(), "/profile");
        assert_eq!(ctx.context_cwd(), "/cli");
        assert!(ctx.turn_origin().is_none() && ctx.turn_client().is_none());
    }
}
