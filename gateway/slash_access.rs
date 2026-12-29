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
            .map(|s| s.trim_start_matches('/').to_ascii_lowercase())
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
    pub fn can_run(&self, user: &str, command: &str) -> bool {
        self.admins.is_empty()
            || self.listed_admin(user)
            || matches!(command, "help" | "whoami")
            || self.allowed.contains(command)
    }
}
