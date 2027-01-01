//! Mirror into an existing session only. No message is transmitted.
use super::platform_registry::core_ships_platform;
use crate::persistence::{
    conversation::messages::{MessageRepository, NewMessage},
    core::identity::SessionId,
    gateway::routing::RoutingRepository,
};
use serde_json::{json, Value};
use std::{collections::BTreeSet, path::Path};

pub fn read_sessions_index(home: &Path) -> Option<Value> {
    let raw = std::fs::read_to_string(home.join("sessions/sessions.json")).ok()?;
    serde_json::from_str(raw.trim_start_matches('\u{feff}')).ok()
}
fn identifier(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}
pub fn find_in_sessions_index(
    index: &Value,
    platform: &str,
    chat: &str,
    thread: &str,
    user: Option<&str>,
) -> Option<String> {
    let mut candidates: Vec<&Value> = index
        .as_object()?
        .iter()
        .filter_map(|(key, entry)| {
            if key.starts_with('_') || !entry.is_object() {
                return None;
            }
            let origin = &entry["origin"];
            let p = origin["platform"]
                .as_str()
                .filter(|s| !s.is_empty())
                .or_else(|| entry["platform"].as_str())?;
            (p.eq_ignore_ascii_case(platform)
                && identifier(&origin["chat_id"]) == chat
                && identifier(&origin["thread_id"]) == thread)
                .then_some(entry)
        })
        .collect();
    if let Some(id) = user.filter(|s| !s.is_empty()) {
        let exact: Vec<_> = candidates
            .iter()
            .copied()
            .filter(|v| identifier(&v["origin"]["user_id"]) == id)
            .collect();
        if !exact.is_empty() {
            candidates = exact
        } else if candidates.len() != 1
            || !identifier(&candidates[0]["origin"]["user_id"]).is_empty()
        {
            return None;
        }
    } else {
        let users: BTreeSet<_> = candidates
            .iter()
            .map(|v| identifier(&v["origin"]["user_id"]))
            .filter(|s| !s.trim().is_empty())
            .collect();
        if users.len() > 1 {
            return None;
        }
    }
    candidates
        .into_iter()
        .max_by_key(|v| identifier(&v["updated_at"]))?["session_id"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .map(str::to_owned)
}

pub struct MirrorTarget<'a> {
    pub platform: &'a str,
    pub chat_id: &'a str,
    pub thread_id: Option<&'a str>,
    pub user_id: Option<&'a str>,
    /// Explicit IDs must come from the authenticated session context.
    pub session_id: Option<&'a str>,
}
pub fn find_session_id(
    routes: &impl RoutingRepository,
    index: Option<&Value>,
    target: &MirrorTarget<'_>,
) -> Option<String> {
    if !core_ships_platform(target.platform) && target.platform != "local" {
        return None;
    }
    if let Some(id) = target.session_id.filter(|s| !s.trim().is_empty()) {
        return Some(id.into());
    }
    if target.chat_id.is_empty() {
        return None;
    }
    let probes = match target.thread_id {
        Some(id) => vec![id],
        None => vec!["1", "", target.chat_id],
    };
    for &probe in &probes {
        match routes.session_for_origin(
            target.platform,
            target.chat_id,
            Some(probe),
            target.user_id,
        ) {
            Ok(Some(id)) if !id.trim().is_empty() => return Some(id),
            Err(_) => break,
            _ => {}
        }
    }
    let index = index?;
    probes.into_iter().find_map(|probe| {
        find_in_sessions_index(
            index,
            target.platform,
            target.chat_id,
            probe,
            target.user_id,
        )
    })
}
pub fn mirror_to_session(
    routes: &impl RoutingRepository,
    messages: &impl MessageRepository,
    index: Option<&Value>,
    target: &MirrorTarget<'_>,
    text: &str,
    role: &str,
) -> bool {
    if !matches!(role, "assistant" | "user") {
        return false;
    }
    let Some(id) = find_session_id(routes, index, target) else {
        return false;
    };
    let Ok(message) = NewMessage::from_live(&json!({"role":role,"content":text})) else {
        return false;
    };
    messages.append(SessionId(id), message, None, 300.0).is_ok()
}

crate::native::inputs::fields! {
    Message {
        content,
        role => "assistant",
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        origin || {},
        platform => "",
        updated_at => "",
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Origin {
        chat_id => "",
        platform,
        thread_id || "",
    }
}

crate::native::inputs::normalized! {
    Entry {
        platform_lower ["platform"] lower false false => "",
    }
}
