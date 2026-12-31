//! Local discussion validation, identity reconstruction and publication planning.
use crate::{
    persistence::{
        gateway::hosted_rooms::{HostedTaskIdentity, RoomResult},
        sqlite::gateway::_hosted_rooms_common::invalid,
    },
    session_rules::{hosted_attachments, hosted_rooms as rules, hosted_tasks as tasks},
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
pub const MAX_DISCUSSION_MEMBERS: usize = 6;
pub const MIN_DISCUSSION_MEMBERS: usize = 2;
pub const MAX_DISCUSSION_ROUNDS: usize = 3;
pub const MAX_DISCUSSION_MESSAGES: usize = 10;
pub const MAX_DISCUSSION_DELTA_LINES: usize = 24;
pub const MAX_USER_TEXT_BYTES: usize = 64 * 1024;
pub const MAX_MEMBER_TEXT_BYTES: usize = 64 * 1024;
pub const MAX_TURN_TOOL_RECORDS: usize = 32;
fn hash(text: &str) -> String {
    format!("{:x}", Sha256::digest(text.as_bytes()))
}
fn coord(part: &str, prefix: char) -> Option<usize> {
    let s = part.strip_prefix(prefix)?;
    let n = s.parse::<usize>().ok()?;
    (s == n.to_string()).then_some(n)
}
pub fn turn_round(turn: &str) -> Option<usize> {
    let fields: Vec<_> = turn.split('.').collect();
    if fields.len() != 5
        || coord(fields[0], 'd')? == 0
        || coord(fields[2], 'p')? >= MAX_DISCUSSION_MEMBERS
        || coord(fields[3], 's')? == 0
    {
        return None;
    }
    let digest = fields[4].strip_prefix('m')?;
    if digest.len() != 24
        || !digest
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    {
        return None;
    }
    coord(fields[1], 'r')
}
pub fn is_pass_text(text: &str) -> bool {
    let text = text.trim();
    if text.is_empty() {
        return true;
    }
    let text = text.strip_suffix('.').unwrap_or(text);
    let text = text.strip_prefix('(').unwrap_or(text);
    let text = text.strip_suffix(')').unwrap_or(text);
    text.trim().eq_ignore_ascii_case("pass")
}
pub fn validate_user_payload(payload: &Value) -> Result<Value, String> {
    if payload
        .as_object()
        .ok_or("invalid user payload")?
        .keys()
        .any(|k| !matches!(k.as_str(), "text" | "thread_id" | "attachments"))
    {
        return Err("unexpected user input field".into());
    }
    let thread = rules::identifier(&payload["thread_id"], "thread_id", 128)?;
    let text = payload["text"]
        .as_str()
        .filter(|s| s.len() <= MAX_USER_TEXT_BYTES)
        .ok_or("invalid user text")?;
    let mut out = json!({"thread_id":thread,"text":text});
    if let Some(files) = payload.get("attachments") {
        out["attachments"] = json!(hosted_attachments::validate_manifest(files)?)
    }
    if text.trim().is_empty() && out["attachments"].as_array().is_none_or(Vec::is_empty) {
        return Err("missing user content".into());
    }
    Ok(out)
}
pub struct Member {
    pub member_id: String,
    pub handle: String,
    pub profile: String,
    pub display_name: String,
    aliases: Vec<String>,
}
pub fn validate_roster(raw: &Value, profiles: &[String]) -> Result<Vec<Member>, String> {
    let raw = raw
        .as_array()
        .filter(|a| (MIN_DISCUSSION_MEMBERS..=MAX_DISCUSSION_MEMBERS).contains(&a.len()))
        .ok_or("invalid roster size")?;
    let mut members = Vec::new();
    let mut handles = BTreeSet::from(["all".to_owned(), "everyone".to_owned()]);
    let mut ids = BTreeSet::new();
    let mut targets = BTreeSet::new();
    for item in raw {
        if item.as_object().ok_or("invalid member")?.keys().any(|k| {
            !matches!(
                k.as_str(),
                "member_id" | "profile" | "handle" | "display_name" | "target"
            )
        }) {
            return Err("unknown member field".into());
        }
        let member_id = rules::identifier(&item["member_id"], "member id", 128)?;
        let profile = rules::identifier(&item["profile"], "profile", 128)?;
        let handle = rules::identifier(&item["handle"], "handle", 128)?;
        if !profiles.contains(&profile)
            || !item["target"].is_null()
                && item["target"] != json!({"kind":"local","profile":profile})
        {
            return Err("local profile required".into());
        }
        if !ids.insert(member_id.to_lowercase())
            || !handles.insert(handle.to_lowercase())
            || !targets.insert(profile.to_lowercase())
        {
            return Err("duplicate or reserved member".into());
        }
        let display_name = match item.get("display_name") {
            None => "",
            Some(s) => s.as_str().ok_or("invalid display name")?.trim(),
        };
        if display_name.chars().count() > rules::MAX_ACTOR_LABEL_CHARS {
            return Err("display name too long".into());
        }
        let mut aliases = vec![profile.to_lowercase()];
        if profile.eq_ignore_ascii_case("default")
            && !profiles.iter().any(|s| s.eq_ignore_ascii_case("amateras"))
        {
            aliases.push("amateras".into())
        }
        members.push(Member {
            member_id,
            profile,
            handle,
            display_name: display_name.into(),
            aliases,
        });
    }
    Ok(members)
}
pub fn resolve_mentions<'a>(
    texts: &[&str],
    members: &'a [Member],
    default_all: bool,
) -> Vec<&'a Member> {
    let mut chosen = BTreeSet::new();
    for text in texts {
        for token in text.split('@').skip(1) {
            let name: String = token
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || "._:-".contains(*c))
                .collect();
            if !name
                .as_bytes()
                .first()
                .is_some_and(u8::is_ascii_alphanumeric)
            {
                continue;
            }
            let name = name.to_ascii_lowercase();
            if matches!(name.as_str(), "all" | "everyone") {
                return members.iter().collect();
            }
            if let Some(m) = members
                .iter()
                .find(|m| m.handle.eq_ignore_ascii_case(&name))
                .or_else(|| members.iter().find(|m| m.aliases.contains(&name)))
            {
                chosen.insert(m.member_id.as_str());
            }
        }
    }
    members
        .iter()
        .filter(|m| (default_all && chosen.is_empty()) || chosen.contains(m.member_id.as_str()))
        .collect()
}
pub fn rotate<'a>(members: &[&'a Member], round: usize) -> Vec<&'a Member> {
    let mut ordered = members.to_vec();
    if !ordered.is_empty() {
        ordered.rotate_left(round % members.len())
    }
    ordered
}
pub fn derive_member_watermarks(
    events: &[Value],
) -> Result<BTreeMap<(String, String), i64>, String> {
    let mut marks = BTreeMap::new();
    let mut terminals = BTreeMap::<&str, (&str, i64)>::new();
    let mut prior = BTreeMap::<&str, &Value>::new();
    let mut last = 0;
    for event in events {
        let seq = event["seq"]
            .as_i64()
            .filter(|n| *n > last)
            .ok_or("invalid event order")?;
        last = seq;
        let id = event["event_id"].as_str().ok_or("missing event id")?;
        if prior.insert(id, event).is_some() {
            return Err("duplicate event".into());
        }
        let kind = event["kind"].as_str().ok_or("missing kind")?;
        if !matches!(
            kind,
            "turn.settled" | "turn.failed" | "turn.cancelled" | "turn.deferred"
        ) {
            continue;
        }
        let p = &event["payload"];
        let task = p["task_id"].as_str().ok_or("missing task")?;
        let generation = p["execution_generation"].as_i64().unwrap_or_default();
        if let Some((old, g)) = terminals.insert(task, (kind, generation)) {
            if old != "turn.deferred" || kind == "turn.deferred" && generation <= g {
                return Err("duplicate terminal event".into());
            }
        }
        let key = (
            rules::identifier(&p["thread_id"], "thread", 128)?,
            rules::identifier(&p["member_id"], "member", 128)?,
        );
        let mut seen = tasks::seen_through(kind, p);
        if kind == "turn.settled" && p["passed"] != true {
            let msg = prior
                .get(p["message_event_id"].as_str().ok_or("missing message id")?)
                .ok_or("missing member message")?;
            if msg["kind"] != "message.member"
                || ["task_id", "member_id", "thread_id"]
                    .iter()
                    .any(|k| msg["payload"][*k] != p[*k])
            {
                return Err("mismatched message".into());
            }
            let discussion = prior
                .get(
                    p["discussion_event_id"]
                        .as_str()
                        .ok_or("missing discussion")?,
                )
                .ok_or("missing discussion")?;
            if seen
                >= discussion["seq"]
                    .as_i64()
                    .ok_or("missing discussion sequence")?
            {
                seen = seen.max(msg["seq"].as_i64().unwrap_or(0))
            }
        }
        let mark = marks.entry(key).or_insert(0i64);
        *mark = (*mark).max(seen);
    }
    Ok(marks)
}
pub struct DiscussionTaskPlan {
    pub identity: HostedTaskIdentity,
    pub payload: Value,
    pub coordinates: Value,
    pub seen: i64,
}
#[allow(clippy::too_many_arguments)] // Keep the upstream call signature.
pub fn make_task_plan(
    room: &str,
    source: &Value,
    member: &Member,
    position: usize,
    round: usize,
    seen: i64,
    prompt: &str,
    context: Option<&Value>,
) -> RoomResult<DiscussionTaskPlan> {
    if position >= MAX_DISCUSSION_MEMBERS || round >= MAX_DISCUSSION_ROUNDS || seen < 1 {
        return Err(invalid("invalid turn coordinates"));
    }
    let seq = source["seq"]
        .as_i64()
        .filter(|n| *n > 0)
        .ok_or_else(|| invalid("invalid event sequence"))?;
    let thread =
        rules::identifier(&source["payload"]["thread_id"], "thread_id", 128).map_err(invalid)?;
    let event =
        rules::identifier(&source["event_id"], "discussion_event_id", 128).map_err(invalid)?;
    let target = json!({"kind":"local","profile":member.profile});
    let member_hash = hash(&format!(
        "{}\0{}\0{}\0{}",
        member.member_id, member.profile, member.handle, target
    ));
    let turn = format!(
        "d{seq}.r{round}.p{position}.s{seen}.m{}",
        &member_hash[..24]
    );
    let mut seed = json!({"discussion_event_id":event,"member_id":member.member_id,"member_index":position,
        "prompt_sha256":hash(prompt),"room_id":room,"round_index":round,"seen_through_seq":seen,"source_event_seq":seq,"thread_id":thread});
    let mut payload = json!({"target_member_id":member.member_id,"target_profile":member.profile,"prompt":prompt,"source_event_seq":seq});
    if let Some(ctx) = context {
        seed["input_context"] = ctx.clone();
        payload["input_context"] = ctx.clone()
    }
    let (payload, _, _) = tasks::normalize_task_payload(&payload).map_err(invalid)?;
    let task = format!("dtask:{}", &hash(&rules::compact_json(&seed, true))[..48]);
    let identity = HostedTaskIdentity::new(room, &task, &thread, &turn)?;
    let coordinates = json!({"discussion_event_id":event,"member_id":member.member_id,"member_index":position,
        "round_index":round,"task_id":task,"thread_id":thread,"turn_id":turn});
    Ok(DiscussionTaskPlan {
        identity,
        payload,
        coordinates,
        seen,
    })
}
pub fn turn_tool_records(value: &Value) -> Vec<Value> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .take(MAX_TURN_TOOL_RECORDS)
        .filter_map(|item| {
            let name = item["name"].as_str()?.trim();
            if name.is_empty() {
                return None;
            }
            let name: String = rules::room_tool_name(name).chars().take(128).collect();
            let mut record =
                json!({"name":name,"status":if item["status"]=="error"{"error"}else{"ok"}});
            if let Some(n) = item["duration_s"]
                .as_f64()
                .filter(|n| *n >= 0.0 && n.is_finite())
            {
                record["duration_s"] = json!(if n < f64::MAX / 1000.0 {
                    (n * 1000.0).round_ties_even() / 1000.0
                } else {
                    n
                });
            }
            Some(record)
        })
        .collect()
}

crate::native::records::record! {
    pub struct DiscussionMember {
        member_id: String,
        profile: String,
        handle: String,
        display_name: String => "",
        target: Option<std::collections::BTreeMap<String, serde_json::Value>> => null,
        aliases: Vec<String> => [],
    }
}

crate::native::records::record! {
    pub struct EventPlan {
        event_id: String,
        kind: String,
        actor: std::collections::BTreeMap<String, String>,
        payload: std::collections::BTreeMap<String, serde_json::Value>,
        authority_gateway_id: String,
        authority_epoch: i64,
    }
}

crate::native::failure::named! {
    DiscussionPolicyError: ["ValueError", "Exception"],
    DiscussionValidationError: ["DiscussionPolicyError", "ValueError", "Exception"],
    DiscussionReconstructionError: ["DiscussionPolicyError", "ValueError", "Exception"],
}
