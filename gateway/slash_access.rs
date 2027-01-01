//! Command permissions within one trusted platform configuration.
use serde_json::Value;
use std::collections::HashSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChatKind {
    Direct,
    Group,
}

#[derive(Clone, Default)]
pub struct SlashAccessPolicy {
    admins: HashSet<String>,
    allowed: HashSet<String>,
}

pub(super) fn ids(value: &Value) -> Result<HashSet<String>, &'static str> {
    let items: Vec<String> = match value {
        Value::Null => vec![],
        Value::String(s) => s.split(',').map(str::to_owned).collect(),
        Value::Number(n) if n.is_u64() => vec![n.to_string()],
        Value::Array(a) => a
            .iter()
            .map(|v| match v {
                Value::String(s) => Ok(s.clone()),
                Value::Number(n) if n.is_u64() => Ok(n.to_string()),
                _ => Err("invalid policy list entry"),
            })
            .collect::<Result<_, _>>()?,
        _ => return Err("invalid policy list"),
    };
    Ok(items
        .into_iter()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .collect())
}

impl SlashAccessPolicy {
    pub fn from_extra(extra: &Value, kind: ChatKind) -> Result<Self, &'static str> {
        if !extra.is_object() {
            return Err("invalid platform configuration");
        }
        let (admins, commands) = match kind {
            ChatKind::Direct => ("allow_admin_from", "user_allowed_commands"),
            ChatKind::Group => ("group_allow_admin_from", "group_user_allowed_commands"),
        };
        let mut allowed = ids(&extra[commands])?;
        if kind == ChatKind::Direct && allowed.is_empty() {
            allowed = ids(&extra["group_user_allowed_commands"])?;
        }
        let mut allowed: HashSet<_> = allowed
            .into_iter()
            .filter_map(|s| {
                let name = s.trim_start_matches('/').to_ascii_lowercase();
                if name.is_empty() {
                    return None;
                }
                Some(
                    lookup_retired_command_keys(&name.replace('_', "-"))
                        .map(str::to_owned)
                        .unwrap_or(name),
                )
            })
            .collect();
        if allowed.contains("approve") {
            allowed.insert("deny".into());
        }
        Ok(Self {
            admins: ids(&extra[admins])?,
            allowed,
        })
    }
    pub(super) fn listed_admin(&self, user: &str) -> bool {
        self.admins.contains(user)
    }
    /// Resolve argument-specific grants before dispatch. Host and administrator gates still apply.
    pub fn can_run_form(&self, user: &str, command: &str, args: &str) -> bool {
        let first = args
            .split_whitespace()
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase();
        match command {
            "goal" if crate::hermes_cli::goal_command::is_subgoal_form(args) => {
                self.can_run(user, "goal-add")
            }
            "model" if first == "--runtime" => self.can_run(user, "model-runtime"),
            "status" => self.can_run(user, "status") || self.can_run(user, "status-egress"),
            "reload" => {
                self.can_run(user, "reload")
                    || lookup_reload_keys(&first).is_some_and(|k| self.can_run(user, k))
            }
            _ => self.can_run(user, command),
        }
    }
    pub fn can_run(&self, user: &str, command: &str) -> bool {
        self.admins.is_empty()
            || self.listed_admin(user)
            || matches!(command, "help" | "whoami")
            || self.allowed.contains(command)
    }
}

pub fn matches_dm_chat_types(value: &str) -> bool {
    matches!(value, "dm" | "direct" | "private" | "")
}

pub fn lookup_retired_command_keys(key: &str) -> Option<&'static str> {
    match key {
        "subgoal" => Some("goal-add"),
        "codex-runtime" => Some("model-runtime"),
        "egress" => Some("status-egress"),
        "commands" => Some("help-pages"),
        "topup" => Some("billing"),
        "reload-mcp" => Some("reload-mcp"),
        "reload-skills" => Some("reload-skills"),
        _ => None,
    }
}

pub fn lookup_reload_keys(key: &str) -> Option<&'static str> {
    match key {
        "mcp" => Some("reload-mcp"),
        "skills" => Some("reload-skills"),
        _ => None,
    }
}

pub fn matches_whatsapp_platforms(value: &str) -> bool {
    matches!(value, "whatsapp" | "whatsapp_cloud")
}

crate::native::inputs::fields! {
    Extra {
        group_user_allowed_commands,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Allowed {
        approve ["approve"],
    }
}
