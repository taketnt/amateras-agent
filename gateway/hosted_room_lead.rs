//! Deterministic lead selection and routing events. No model is invoked here.
use super::hosted_room_context::scheduled_post_kind;
use serde_json::{json, Value};
use std::collections::HashSet;
pub const ASSIGNMENT_EVENT_KIND: &str = "room.assignment";
pub const ASSIGNMENT_FIELDS: [&str; 6] = [
    "discussion_event_id",
    "thread_id",
    "task_id",
    "lead_member_id",
    "member_ids",
    "fallback",
];
fn members(room: &Value) -> &[Value] {
    room["members"].as_array().map(Vec::as_slice).unwrap_or(&[])
}
fn member_id(m: &Value) -> &str {
    m["member_id"].as_str().unwrap_or("")
}
fn gateway(room: &Value) -> Option<&str> {
    room["gateway_id"]
        .as_str()
        .or_else(|| room["authority_gateway_id"].as_str())
        .filter(|s| !s.is_empty())
}
pub fn lead_member<'a>(room: &'a Value, context: &Value) -> Option<&'a Value> {
    if context["routing"] != "lead" {
        return None;
    }
    members(room)
        .iter()
        .find(|m| !member_id(m).is_empty() && context["lead_member_id"] == member_id(m))
}
fn valid_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || "._:-".contains(c)
}
fn mentioned<'a>(room: &'a Value, tag: &str) -> Option<&'a str> {
    if !tag
        .as_bytes()
        .first()
        .is_some_and(u8::is_ascii_alphanumeric)
        || !tag.chars().all(valid_char)
    {
        return None;
    }
    if let Some(m) = members(room).iter().find(|m| {
        m["handle"]
            .as_str()
            .is_some_and(|h| h.eq_ignore_ascii_case(tag))
    }) {
        return Some(member_id(m));
    }
    let mut matches = members(room).iter().filter(|m| {
        m["aliases"].as_array().is_some_and(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .any(|s| s.eq_ignore_ascii_case(tag))
        })
    });
    let first = matches.next()?;
    matches.next().is_none().then(|| member_id(first))
}
fn broadcast(tag: &str) -> bool {
    tag.eq_ignore_ascii_case("all") || tag.eq_ignore_ascii_case("everyone")
}
pub fn routes_through_lead(discussion: &Value, room: &Value, events: &[Value]) -> bool {
    if scheduled_post_kind(&discussion["actor"]).is_some() {
        return false;
    }
    let payload = &discussion["payload"];
    let Some(seq) = discussion["seq"].as_i64() else {
        return false;
    };
    let Some(thread) = payload["thread_id"].as_str() else {
        return false;
    };
    let Some(text) = payload["text"].as_str() else {
        return false;
    };
    for s in text.split('@').skip(1) {
        let tag = s.split(|c| !valid_char(c)).next().unwrap_or("");
        if broadcast(tag) || mentioned(room, tag).is_some() {
            return false;
        }
    }
    !events.iter().any(|e| {
        e["seq"].as_i64().is_some_and(|n| n < seq)
            && matches!(e["kind"].as_str(), Some("message.user" | "message.member"))
            && e["payload"]["thread_id"] == thread
    })
}
pub fn is_routing_task(task: &Value) -> bool {
    task["payload"]["lead_routing"] == true
}
pub fn routing_prompt(
    room: &Value,
    lead: &Value,
    discussion: &Value,
    context: &[String],
) -> String {
    let mut lines = vec![
        format!(
            "Discussion in {}. You are @{}, the room lead.",
            room["name"].as_str().unwrap_or(""),
            lead["handle"].as_str().unwrap_or("")
        ),
        String::new(),
    ];
    lines.extend_from_slice(context);
    lines.push("Members".into());
    for m in members(room) {
        let mut item = format!("- @{}", m["handle"].as_str().unwrap_or(""));
        if let Some(name) = m["display_name"].as_str().filter(|s| !s.is_empty()) {
            item.push_str(&format!(" ({name})"));
        }
        if member_id(m) == member_id(lead) {
            item.push_str(" (you)");
        }
        lines.push(item);
    }
    lines.push(format!(
        "\nUser message\n  {}",
        discussion["payload"]["text"].as_str().unwrap_or("")
    ));
    if let Some(files) = discussion["payload"]["attachments"]
        .as_array()
        .filter(|a| !a.is_empty())
    {
        lines.push("Attached files".into());
        for f in files {
            let name = f["name"]
                .as_str()
                .unwrap_or("file")
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            let kind = f["kind"].as_str().unwrap_or("file");
            let mime = f["mime"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(|s| format!(", {s}"))
                .unwrap_or_default();
            lines.push(format!("  - {name} ({kind}{mime})"));
        }
    }
    lines.push("\nChoose the members best suited to respond, including yourself when appropriate. Leave the answer to the assigned members. Return only a JSON object like {\"assign\":[\"handle\"]}.".into());
    lines.join("\n")
}
fn first_assign_object(text: &str) -> Option<Value> {
    for (i, _) in text.match_indices('{') {
        if let Some(Ok(obj)) = serde_json::Deserializer::from_str(&text[i..])
            .into_iter::<Value>()
            .next()
        {
            if obj.get("assign").is_some() {
                return Some(obj);
            }
        }
    }
    None
}
pub fn parse_assignment(text: &str, room: &Value) -> Vec<String> {
    let Some(answer) = first_assign_object(text) else {
        return vec![];
    };
    let chosen: HashSet<&str> = answer["assign"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(|tag| tag.trim().trim_start_matches('@'))
        .filter(|s| !broadcast(s))
        .filter_map(|tag| mentioned(room, tag))
        .collect();
    members(room)
        .iter()
        .map(member_id)
        .filter(|id| !id.is_empty() && chosen.contains(*id))
        .map(str::to_string)
        .collect()
}
pub fn assignment<'a>(events: &'a [Value], discussion_id: &str) -> Option<&'a Value> {
    events.iter().find(|e| {
        e["kind"] == ASSIGNMENT_EVENT_KIND && e["payload"]["discussion_event_id"] == discussion_id
    })
}
pub fn first_round_members<'a>(
    room: &'a Value,
    lead: &'a Value,
    events: &[Value],
    discussion_id: &str,
    routing_id: &str,
) -> Option<Vec<&'a Value>> {
    if let Some(e) = assignment(events, discussion_id) {
        let ids = e["payload"]["member_ids"].as_array()?;
        return Some(
            members(room)
                .iter()
                .filter(|m| ids.contains(&m["member_id"]))
                .collect(),
        );
    }
    events
        .iter()
        .any(|e| {
            e["kind"]
                .as_str()
                .is_some_and(|k| k.starts_with("turn.") && k != "turn.deferred")
                && e["payload"]["task_id"] == routing_id
        })
        .then(|| vec![lead])
}
pub fn validate_assignment_event(
    kind: &str,
    payload: &Value,
    actor: &Value,
    room: &Value,
) -> Result<(), String> {
    if kind != ASSIGNMENT_EVENT_KIND
        || !payload.as_object().is_some_and(|o| {
            o.len() == ASSIGNMENT_FIELDS.len()
                && ASSIGNMENT_FIELDS.iter().all(|k| o.contains_key(*k))
        })
    {
        return Err("invalid assignment payload".into());
    }
    if actor["kind"] != "gateway" || actor["id"] != gateway(room).ok_or("missing gateway")? {
        return Err("assignment requires the room gateway".into());
    }
    let seated: HashSet<&str> = members(room)
        .iter()
        .map(member_id)
        .filter(|s| !s.is_empty())
        .collect();
    let known = |id: &Value| id.as_str().is_some_and(|s| seated.contains(s));
    if !known(&payload["lead_member_id"])
        || !payload["member_ids"]
            .as_array()
            .is_some_and(|a| !a.is_empty() && a.iter().all(known))
        || !payload["fallback"].is_boolean()
    {
        return Err("assignment must name seated members and a seated lead".into());
    }
    Ok(())
}
pub fn assignment_effect(
    result: &Value,
    task: &Value,
    room: &Value,
    status: &str,
) -> Result<Vec<Value>, String> {
    if !matches!(status, "settled" | "failed") {
        return Ok(vec![]);
    }
    let gw = gateway(room).ok_or("missing gateway")?;
    let id = task["identity"]["task_id"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or("invalid task id")?;
    let lead = member_id(&task["member"]);
    let mut selected = if status == "settled" {
        parse_assignment(result["text"].as_str().unwrap_or(""), room)
    } else {
        vec![]
    };
    let fallback = selected.is_empty();
    if fallback {
        selected.push(lead.into());
    }
    let actor = json!({"kind":"gateway","id":gw});
    let payload = json!({"discussion_event_id":task["discussion_event_id"],"thread_id":task["identity"]["thread_id"],
        "task_id":id,"lead_member_id":lead,"member_ids":selected,"fallback":fallback});
    validate_assignment_event(ASSIGNMENT_EVENT_KIND, &payload, &actor, room)?;
    Ok(vec![
        json!({"event_id":format!("dassign:{}",id.strip_prefix("dtask:").unwrap_or(id)),"kind":ASSIGNMENT_EVENT_KIND,
        "actor":actor,"payload":payload,"authority_gateway_id":gw,"authority_epoch":room["authority_epoch"]}),
    ])
}
