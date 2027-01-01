use super::agent_init_params::GATEWAY_IDENTITY_PARAMS;
use serde_json::{json, Value};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};

#[derive(Default)]
pub struct ProviderWarnings(HashSet<(PathBuf, String, String)>);

impl ProviderWarnings {
    pub(super) fn already_warned(&self, home: &Path, name: &str, kind: &str) -> bool {
        self.0.contains(&(home.into(), name.into(), kind.into()))
    }
    pub fn warn_once(
        &mut self,
        home: &Path,
        name: &str,
        kind: &str,
        message: &str,
        say: &mut impl FnMut(&str),
    ) {
        if self.0.insert((home.into(), name.into(), kind.into())) {
            say(message);
        }
    }
}

pub enum Availability<T> {
    Ready(T),
    Missing,
    Parked(String),
    LoadFailed(String),
    Unavailable(String),
}

pub fn resolve_memory_provider<T>(
    name: &str,
    home: &Path,
    warnings: &mut ProviderWarnings,
    mut load: impl FnMut() -> Availability<T>,
    recover: impl FnOnce() -> bool,
    mut say: impl FnMut(&str),
) -> Option<T> {
    let mut provider = load();
    if matches!(provider, Availability::Missing) && recover() {
        provider = load();
    }
    let (kind, reason) = match provider {
        Availability::Ready(p) => return Some(p),
        Availability::Missing => return None,
        Availability::Parked(s) => ("parked", s),
        Availability::LoadFailed(s) => ("load", s),
        Availability::Unavailable(s) => ("unavailable", s),
    };
    warnings.warn_once(home,name,kind,&format!("Memory provider '{name}' is disabled for this session. Built-in memory remains available. {reason}"),&mut say);
    None
}

pub fn stored_transcript_kwargs(message_count: u64, has_assistant: bool) -> Value {
    json!({"message_count":message_count,"resumed":message_count>0&&has_assistant})
}

pub fn memory_provider_init_kwargs(
    agent: &Value,
    home: &Path,
    platform: &str,
    stored: &Value,
) -> Value {
    let platform = if platform.is_empty() { "cli" } else { platform };
    let context = agent["memory_agent_context"]
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or(match platform {
            "cron" | "subagent" => platform,
            _ => "primary",
        });
    let mut out = stored_transcript_kwargs(
        stored["message_count"].as_u64().unwrap_or_default(),
        stored["has_assistant"] == true,
    );
    out["session_id"] = agent["session_id"].clone();
    out["platform"] = json!(platform);
    out["agent_context"] = json!(context);
    out["amateras_home"] = json!(home.to_string_lossy());
    for &key in GATEWAY_IDENTITY_PARAMS {
        if let Some(v) = agent
            .get(format!("_{key}"))
            .filter(|v| !v.is_null() && *v != "")
        {
            out[key] = v.clone();
        }
    }
    for (src, key, dest) in [
        (agent, "_parent_session_id", "parent_session_id"),
        (agent, "session_cwd", "cwd"),
        (stored, "session_title", "session_title"),
        (stored, "session_title_source", "session_title_source"),
        (agent, "active_profile", "agent_identity"),
    ] {
        if let Some(v) = src[key].as_str().filter(|s| !s.is_empty()) {
            out[dest] = json!(v);
        }
    }
    if out.get("agent_identity").is_some() {
        out["agent_workspace"] = json!("amateras");
    }
    out
}

crate::native::inputs::required! {
    Kwargs {
        platform,
    }
}

crate::native::inputs::assign! {
    Kwargs {
        set_agent_identity ["agent_identity"],
        set_cwd ["cwd"],
        set_notice_callback ["notice_callback"],
        set_parent_session_id ["parent_session_id"],
        set_session_title ["session_title"],
        set_session_title_source ["session_title_source"],
        set_status_callback ["status_callback"],
        set_warning_callback ["warning_callback"],
    }
}
