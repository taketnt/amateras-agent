//! Room discussion routing over validated events. No model is called here.
use super::platforms::api_server_room_grants::identifier;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

pub const ROUTED_EVENT_KIND: &str = "room.routed";
pub const CONTINUED_EVENT_KIND: &str = "room.continued";
pub const MAX_DISCUSSION_CONTINUES: u64 = 5;
pub const ROUTER_RECENT_MESSAGES: usize = 5;
pub const ROUTER_MESSAGE_CHARS: usize = 600;
pub const ROUTER_SYSTEM_PROMPT: &str = r#"You route messages in a group chat between a user and several AI assistants. Decide which members the user's new message is for: pick each member whose role or area the request touches, and only those. Pick everyone only when the message is clearly for the whole group (a greeting, a question to all, a request every member has a part in). Never pick a member only to acknowledge or repeat another. Reply with only a JSON object and nothing else: {"members": ["handle", ...]} or {"members": "everyone"}."#;

pub fn routed_event_id(id: &str) -> String {
    format!("droute:{id}")
}
fn matches_event(event: &Value, kind: &str, id: &str) -> bool {
    event["kind"] == kind && event["payload"]["discussion_event_id"] == id
}
pub fn routed_event<'a>(events: &'a [Value], id: &str) -> Option<&'a Value> {
    events
        .iter()
        .find(|e| matches_event(e, ROUTED_EVENT_KIND, id))
}
#[derive(Debug, PartialEq)]
pub enum Route<'a> {
    NotApplicable,
    Pending,
    Responders(Vec<&'a Value>),
}
pub fn routed_responders<'a>(
    members: &'a [Value],
    id: &str,
    events: &[Value],
    routing: &str,
    through_lead: bool,
) -> Route<'a> {
    if routing != "auto" || !through_lead {
        return Route::NotApplicable;
    }
    let Some(event) = routed_event(events, id) else {
        return Route::Pending;
    };
    let p = &event["payload"];
    Route::Responders(
        members
            .iter()
            .filter(|m| {
                p["everyone"] == true
                    || p["member_ids"]
                        .as_array()
                        .is_some_and(|ids| ids.contains(&m["member_id"]))
            })
            .collect(),
    )
}
pub fn continue_count(events: &[Value], id: &str) -> usize {
    events
        .iter()
        .filter(|e| matches_event(e, CONTINUED_EVENT_KIND, id))
        .count()
}
pub fn resume_round(events: &[Value], id: &str, messages: &[Value]) -> Option<u64> {
    let latest = events
        .iter()
        .filter(|e| matches_event(e, CONTINUED_EVENT_KIND, id))
        .filter_map(|e| e["seq"].as_u64())
        .max()?;
    messages
        .iter()
        .filter(|e| e["seq"].as_u64().is_some_and(|s| s < latest))
        .filter_map(|e| e["payload"]["round_index"].as_u64())
        .max()
        .map_or(Some(0), |n| n.checked_add(1))
}
pub fn continued_through(events: &[Value]) -> BTreeMap<&str, u64> {
    events
        .iter()
        .filter(|e| e["kind"] == CONTINUED_EVENT_KIND)
        .filter_map(|e| {
            Some((
                e["payload"]["discussion_event_id"].as_str()?,
                e["seq"].as_u64()?,
            ))
        })
        .collect()
}
fn check(payload: &Value, actor: &Value, room: &Value, count: usize) -> Result<(), &'static str> {
    if actor["kind"] != "gateway"
        || !identifier(&room["gateway_id"])
        || actor["id"] != room["gateway_id"]
    {
        return Err("room gateway required");
    }
    if payload.as_object().is_none_or(|m| m.len() != count)
        || !identifier(&payload["thread_id"])
        || !identifier(&payload["discussion_event_id"])
    {
        return Err("invalid routing payload");
    }
    Ok(())
}
pub fn validate_routed_event(
    payload: &Value,
    actor: &Value,
    room: &Value,
) -> Result<(), &'static str> {
    check(payload, actor, room, 5)?;
    let everyone = payload["everyone"].as_bool().ok_or("invalid everyone")?;
    let ids = payload["member_ids"]
        .as_array()
        .ok_or("missing member_ids")?;
    let members = room["members"].as_array().ok_or("missing members")?;
    let mut seen = BTreeSet::new();
    if !payload["fallback"].is_boolean()
        || everyone != ids.is_empty()
        || ids.iter().any(|id| {
            !identifier(id)
                || !seen.insert(id.as_str())
                || !members.iter().any(|m| &m["member_id"] == id)
        })
    {
        return Err("must name seated members or everyone");
    }
    Ok(())
}
pub fn validate_continued_event(
    payload: &Value,
    actor: &Value,
    room: &Value,
) -> Result<(), &'static str> {
    check(payload, actor, room, 3)?;
    payload["grant"]
        .as_u64()
        .filter(|v| (1..=MAX_DISCUSSION_CONTINUES).contains(v))
        .map(|_| ())
        .ok_or("invalid grant")
}
pub fn paused_discussion(events: &[Value], id: &str) -> Option<Value> {
    let mut bounded = None;
    let mut grants = 0;
    for e in events
        .iter()
        .filter(|e| e["payload"]["discussion_event_id"] == id)
    {
        match e["kind"].as_str() {
            Some(CONTINUED_EVENT_KIND) => {
                grants += 1;
                bounded = None
            }
            Some("room.activity") => bounded = (e["payload"]["status"] == "bounded").then_some(e),
            _ => (),
        }
    }
    let event = bounded?;
    let thread = &event["payload"]["thread_id"];
    let source = events.iter().find(|e| e["event_id"] == id).unwrap_or(event)["seq"].as_u64()?;
    if events.iter().any(|e| {
        e["seq"].as_u64().is_some_and(|s| s > source)
            && (matches!(
                e["kind"].as_str(),
                Some("room.stop_requested" | "room.members_changed")
            ) || e["kind"] == "message.user" && &e["payload"]["thread_id"] == thread)
    }) {
        return None;
    }
    Some(json!({"thread_id":thread,"grant":grants+1}))
}
pub fn routed_payload(id: &str, thread: &str, members: Option<&[String]>) -> Value {
    json!({"discussion_event_id":id,"thread_id":thread,"member_ids":members.unwrap_or_default(),
        "everyone":members.unwrap_or_default().is_empty(),"fallback":members.is_none()})
}
fn flat(text: &str, limit: usize, ellipsis: bool) -> String {
    let s = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut out: String = s.chars().take(limit).collect();
    if ellipsis && s.len() > out.len() {
        out.push_str("...")
    }
    out
}
pub fn router_prompt(
    name: &str,
    purpose: &str,
    notes: &str,
    roster: &[Value],
    recent: &[Value],
    message: &str,
    attachments: &[String],
) -> String {
    let mut lines = vec![format!("Room: {name}")];
    if !purpose.is_empty() {
        lines.push(format!("Purpose: {purpose}"))
    }
    if !notes.is_empty() {
        lines.push(format!("Notes: {:.2000}", notes))
    }
    lines.push("\nMembers:".into());
    for m in roster {
        let handle = m["handle"].as_str().unwrap_or_default();
        let mut line = format!("- @{handle}");
        if let Some(n) = m["name"].as_str().filter(|n| !n.is_empty() && *n != handle) {
            line.push_str(&format!(" ({n})"))
        }
        let role = flat(m["description"].as_str().unwrap_or_default(), 300, false);
        if !role.is_empty() {
            line.push_str(&format!(": {role}"))
        }
        lines.push(line)
    }
    if !recent.is_empty() {
        lines.push("\nRecent messages (oldest first):".into());
        for m in recent {
            lines.push(format!(
                "  {}: {}",
                m["author"].as_str().unwrap_or_default(),
                flat(
                    m["text"].as_str().unwrap_or_default(),
                    ROUTER_MESSAGE_CHARS,
                    true
                )
            ))
        }
    }
    lines.push(format!("\nThe user's new message:\n  {:.20000}", message));
    if !attachments.is_empty() {
        lines.push(format!("Attached files: {}", attachments.join(", ")))
    }
    lines.join("\n")
}
/// An empty selection indicates everyone. Invalid answers return None.
pub fn parse_router_answer(text: &str, handles: &BTreeMap<String, String>) -> Option<Vec<String>> {
    let mut raw = text.trim();
    if raw.starts_with("\x60\x60\x60") {
        raw = raw.trim_matches('\x60');
        raw = raw.strip_prefix("json").unwrap_or(raw).trim()
    }
    let v: Value = serde_json::from_str(raw).ok()?;
    if v.as_object()?.len() != 1 {
        return None;
    }
    if v["members"] == "everyone" {
        return Some(vec![]);
    }
    let ids = v["members"].as_array()?;
    if ids.is_empty() {
        return None;
    }
    let mut seen = BTreeSet::new();
    ids.iter()
        .map(|id| {
            let key = id.as_str()?.trim().trim_start_matches('@').to_lowercase();
            if !seen.insert(key.clone()) {
                return None;
            }
            handles.get(&key).cloned()
        })
        .collect()
}
