//! Room protocol, membership, replication and work record validation.
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fmt::Write;

type Checked<T> = Result<T, String>;

pub const PROTOCOL_VERSION: usize = 2;
pub const MAX_ROOM_ID_CHARS: usize = 128;
pub const MAX_EVENT_ID_CHARS: usize = 128;
pub const MAX_ROOM_NAME_CHARS: usize = 200;
pub const MAX_EVENT_KIND_CHARS: usize = 64;
pub const MAX_ACTOR_ID_CHARS: usize = 128;
pub const MAX_ACTOR_LABEL_CHARS: usize = 200;
pub const MAX_MEMBERS: usize = 128;
pub const MAX_MEMBERS_JSON_BYTES: usize = 131072;
pub const MAX_EVENT_JSON_BYTES: usize = 262144;
pub const MAX_LOG_LIMIT: usize = 500;
pub const MAX_LOG_PAGE_BYTES: usize = 2097152;
pub const MAX_ROOM_LIST_LIMIT: usize = 500;
pub const MAX_ACTIVE_ROOMS: usize = 256;
pub const MAX_DISBANDED_ROOM_TOMBSTONES: usize = 512;
pub const DISBANDED_ROOM_RETENTION_SECONDS: usize = 7776000;
pub const MAX_EVENTS_PER_ROOM: usize = 50000;
pub const MAX_ROOM_EVENT_BYTES: usize = 268435456;
pub const MAX_GATEWAY_EVENT_BYTES: usize = 16777216;
pub const CONTROL_EVENT_COUNT_RESERVE: usize = 64;
pub const CONTROL_EVENT_BYTE_RESERVE: usize = 1048576;
pub const JOURNAL_MODE_LOCK_RETRIES: usize = 8;
pub const CONTROL_EVENT_KINDS: &[&str] = &[
    "authority.claimed",
    "authority.lost",
    "room.disbanded",
    "room.stop_requested",
];
fn event_kinds(actor: &str) -> Checked<&'static [&'static str]> {
    match actor {
        "user" => Ok(&["message.user"]),
        "member" => Ok(&["message.member"]),
        "gateway" => Ok(&[
            "member.unavailable",
            "room.activity",
            "room.assignment",
            "room.continued",
            "room.routed",
            "room.stop_requested",
            "turn.cancelled",
            "turn.deferred",
            "turn.failed",
            "turn.reassigned",
            "turn.settled",
            "turn.started",
            "turn.tools",
        ]),
        "system" => Ok(&[
            "authority.claimed",
            "authority.lost",
            "room.context_set",
            "room.created",
            "room.disbanded",
            "room.members_changed",
            "room.renamed",
        ]),
        _ => Err("invalid actor.kind".into()),
    }
}
pub const CONTEXT_EVENT_KIND: &str = "room.context_set";
pub const MAX_PURPOSE_CHARS: usize = 500;
pub const MAX_NOTES_BYTES: usize = 4096;
pub const ROUTING_MODES: &[&str] = &["everyone", "lead", "auto"];
pub const MAX_REPLICA_ROOMS: usize = 256;
pub const MAX_REPLICA_EVENT_BYTES: usize = 268435456;
pub const VERSION: usize = 1;
pub const PERMISSION: &str = "work_records";
pub const MAX_TASKS: usize = 128;
pub const MAX_RECEIPTS: usize = 256;
pub const MAX_BYTES: usize = 131072;
pub const MAX_STORE_BYTES: usize = 4194304;
pub const MAX_STORE_ROWS: usize = 512;
pub const SOURCE_TABLE: &str = "hosted_room_work_records_source";
pub const LIMITATIONS: &[&str] = &[
    "process_local_approvals_not_captured",
    "field_journals_not_captured",
    "external_effects_not_captured",
    "absent_record_is_not_non_admission",
    "not_execution_checkpoint",
];
pub const PHASES: &[&str] = &[
    "cancelled",
    "deferred",
    "failed",
    "indeterminate",
    "queued",
    "running",
    "settled",
    "stopping",
];
pub const TASK_FIELDS: &[&str] = &[
    "cancel_generation",
    "cancel_id",
    "execution_generation",
    "member_id",
    "payload_sha256",
    "phase",
    "profile",
    "settlement_id",
    "source_event_seq",
    "task_id",
    "thread_id",
    "turn_id",
];
pub const RECEIPT_FIELDS: &[&str] = &[
    "authority_epoch",
    "authority_gateway_id",
    "execution_generation",
    "home_install_id",
    "member_id",
    "room_id",
    "run_id",
    "session_id",
    "target_install_id",
    "target_profile",
    "task_id",
];
pub const FIELDS: &[&str] = &[
    "authority",
    "availability",
    "digest",
    "history",
    "home_install_id",
    "limitations",
    "reason",
    "receipts",
    "revision",
    "room_id",
    "roster_sha256",
    "stop",
    "tasks",
    "version",
];
pub const INVALID_TABLE: &str = "hosted_room_work_records_invalid";
pub const MAX_AUTHORITY_SPANS: usize = 1024;

pub fn identifier(value: &Value, label: &str, max_chars: usize) -> Checked<String> {
    let s = value
        .as_str()
        .ok_or_else(|| format!("{label} must be a string"))?
        .trim();
    if s.len() > max_chars
        || !s.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
        || !s
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._:-".contains(&b))
    {
        return Err(format!("invalid {label}"));
    }
    Ok(s.into())
}
pub fn bounded_int(value: &Value, message: &str, low: i64, high: Option<i64>) -> Checked<i64> {
    value
        .as_i64()
        .filter(|v| *v >= low && high.is_none_or(|h| *v <= h))
        .ok_or_else(|| message.into())
}
pub fn text(value: &Value, label: &str, max_bytes: usize, strip: bool) -> Checked<String> {
    let s = value
        .as_str()
        .ok_or_else(|| format!("{label} must be a string"))?;
    if s.trim().is_empty() {
        return Err(format!("{label} must not be empty"));
    }
    let s = if strip { s.trim() } else { s };
    if s.len() > max_bytes {
        return Err(format!("{label} is too large"));
    }
    Ok(s.into())
}
pub fn compact_json(value: &Value, ensure_ascii: bool) -> String {
    let encoded = value.to_string();
    if !ensure_ascii {
        return encoded;
    }
    let mut out = String::with_capacity(encoded.len());
    for unit in encoded.encode_utf16() {
        if unit < 127 {
            out.push(unit as u8 as char)
        } else {
            write!(out, "\\u{unit:04x}").unwrap()
        }
    }
    out
}
pub fn canonical_json(
    value: &Value,
    label: &str,
    max_bytes: usize,
    ascii: bool,
) -> Checked<String> {
    let encoded = compact_json(value, ascii);
    if encoded.len() > max_bytes {
        return Err(format!("{label} is too large"));
    }
    Ok(encoded)
}
fn hash(s: &str) -> String {
    format!("{:x}", Sha256::digest(s.as_bytes()))
}
pub fn user_event_id(value: &Value) -> Checked<String> {
    Ok(format!(
        "user:{}",
        hash(&identifier(value, "event_id", MAX_EVENT_ID_CHARS)?)
    ))
}
pub fn room_tool_name(name: &str) -> String {
    let Some(rest) = name.strip_prefix("mcp__") else {
        return name.into();
    };
    if name.chars().count() == 64
        && name
            .rsplit_once('_')
            .is_some_and(|(_, suffix)| is_hex(suffix, 8))
    {
        return "mcp__tool".into();
    }
    format!("mcp__{}", rest.rsplit("__").next().unwrap_or_default())
}
fn is_hex(s: &str, n: usize) -> bool {
    s.len() == n
        && s.bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}
pub fn validate_actor(value: &Value, kind: &str) -> Checked<(Value, String)> {
    let obj = value.as_object().ok_or("actor must be an object")?;
    let unknown: Vec<_> = obj
        .keys()
        .map(String::as_str)
        .filter(|k| {
            !matches!(
                *k,
                "kind" | "id" | "display_name" | "profile" | "connection_id"
            )
        })
        .collect();
    if !unknown.is_empty() {
        return Err(format!("unknown actor fields: {}", unknown.join(", ")));
    }
    let actor = value["kind"].as_str().ok_or("invalid actor.kind")?;
    if !event_kinds(actor)?.contains(&kind) {
        return Err(format!("actor kind '{actor}' cannot append '{kind}'"));
    }
    let mut out =
        json!({"kind":actor,"id":identifier(&value["id"],"actor.id",MAX_ACTOR_ID_CHARS)?});
    for (key, max) in [
        ("display_name", MAX_ACTOR_LABEL_CHARS),
        ("profile", MAX_ACTOR_ID_CHARS),
        ("connection_id", MAX_ACTOR_ID_CHARS),
    ] {
        if value[key].is_null() {
            continue;
        }
        let s = value[key]
            .as_str()
            .ok_or_else(|| format!("actor.{key} must be a string"))?
            .trim();
        if s.chars().count() > max {
            return Err(format!("actor.{key} is too long"));
        }
        if !s.is_empty() {
            out[key] = json!(s)
        }
    }
    let encoded = canonical_json(&out, "actor", 4096, false)?;
    Ok((out, encoded))
}
pub fn validate_context(purpose: &str, notes: &str, routing: &str, lead: &str) -> Checked<Value> {
    let purpose = purpose.split_whitespace().collect::<Vec<_>>().join(" ");
    let notes = notes.trim();
    if purpose.chars().count() > MAX_PURPOSE_CHARS {
        return Err("purpose must be at most 500 characters".into());
    }
    if notes.len() > MAX_NOTES_BYTES {
        return Err("notes must be at most 4096 bytes".into());
    }
    if !ROUTING_MODES.contains(&routing) {
        return Err("routing must be 'everyone', 'lead' or 'auto'".into());
    }
    if routing == "lead" && lead.trim().is_empty() {
        return Err("lead routing needs a lead_member_id".into());
    }
    Ok(
        json!({"purpose":purpose,"notes":notes,"routing":routing,"lead_member_id":if routing=="lead"{lead.trim()}else{""}}),
    )
}
pub fn context_from_payload(payload: &Value) -> Value {
    let mut context = json!({"purpose":"","notes":"","routing":"everyone","lead_member_id":""});
    for (key, default) in context.as_object_mut().unwrap() {
        if let Some(s) = payload[key].as_str().filter(|s| !s.is_empty()) {
            *default = json!(s)
        }
    }
    context
}
pub fn retry_fields(context: &Value, original: &Value) -> Value {
    let mut out = context.clone();
    let empty = context_from_payload(&Value::Null);
    if let Some(map) = out.as_object_mut() {
        map.retain(|k, v| original.get(k).is_some() || v != &empty[k])
    }
    out
}
pub fn room_grant_scope_key(claims: &Value) -> Checked<String> {
    let mut scope = json!({});
    for key in [
        "room_id",
        "home_install_id",
        "authority_gateway_id",
        "authority_epoch",
        "member_id",
        "target_install_id",
        "target_profile",
    ] {
        scope[key] = match &claims[key] {
            Value::String(s) if !s.is_empty() => json!(s),
            Value::Number(n) if n.as_i64().is_some_and(|n| n != 0) => json!(n.to_string()),
            _ => return Err("room grant scope is incomplete".into()),
        };
    }
    Ok(hash(&compact_json(&scope, true)))
}
pub fn control_event(
    kind: &str,
    epoch: i64,
    payload: &Value,
) -> Checked<(String, String, String, String)> {
    Ok((
        format!("system:authority-{kind}:{epoch}"),
        format!("authority.{kind}"),
        json!({"kind":"system","id":"authority-control"}).to_string(),
        canonical_json(payload, "payload", MAX_EVENT_JSON_BYTES, false)?,
    ))
}
pub fn validate_page(page: &Value) -> Checked<(&[Value], Value)> {
    if !page.is_object() {
        return Err("page must be an object".into());
    }
    let events = page["events"]
        .as_array()
        .ok_or("page.events must be a list")?;
    let auth = &page["authority"];
    if !auth.is_object() {
        return Err("page.authority is required for replication".into());
    }
    let gateway = identifier(
        &auth["gateway_id"],
        "page.authority.gateway_id",
        MAX_ACTOR_ID_CHARS,
    )?;
    let epoch = bounded_int(
        &auth["epoch"],
        "page.authority.epoch must be a positive integer",
        1,
        None,
    )?;
    let mut previous = None;
    for event in events {
        if !event.is_object() {
            return Err("page events must be objects".into());
        }
        let seq = bounded_int(
            &event["seq"],
            "event.seq must be a positive integer",
            1,
            None,
        )?;
        if previous.is_some_and(|p| p != seq - 1) {
            return Err("page events must be contiguous".into());
        }
        previous = Some(seq);
        for field in ["event_id", "kind"] {
            if event[field].as_str().is_none_or(str::is_empty) {
                return Err(format!("event.{field} must be a non-empty string"));
            }
        }
        if !event["actor"].is_object() {
            return Err("event.actor must be an object".into());
        }
        if event.get("payload").is_none() {
            return Err("event.payload is required".into());
        }
    }
    Ok((events, json!({"gateway_id":gateway,"epoch":epoch})))
}

pub fn validate_members(members: &Value) -> Checked<(&[Value], String)> {
    let rows = members.as_array().ok_or("members must be a list")?;
    if rows.len() > MAX_MEMBERS {
        return Err("too many room members".into());
    }
    if !rows.iter().all(Value::is_object) {
        return Err("each room member must be an object".into());
    }
    Ok((
        rows,
        canonical_json(members, "members", MAX_MEMBERS_JSON_BYTES, false)?,
    ))
}
fn unset(value: &Value) -> bool {
    value.is_null() || value.as_object().is_some_and(|m| m.is_empty())
}
pub fn legacy_members_match(existing: &str, proposed: &[Value]) -> bool {
    let Ok(Value::Array(rows)) = serde_json::from_str(existing) else {
        return false;
    };
    rows.len() == proposed.len()
        && rows.into_iter().zip(proposed).all(|(mut old, new)| {
            if !old.is_object() || !new.is_object() {
                return false;
            }
            if unset(&old["target"]) {
                old.as_object_mut().unwrap().remove("target");
                if let Some(v) = new.get("target") {
                    old["target"] = v.clone()
                }
            }
            old == *new
        })
}
pub fn repin_peer_member(
    members: &[Value],
    member_id: &str,
    target_profile: &str,
    catalog: &Value,
) -> Checked<Option<Vec<Value>>> {
    let install = catalog["installation_id"]
        .as_str()
        .ok_or("invalid installation")?;
    let pin = catalog["catalog_digest"]
        .as_str()
        .ok_or("invalid catalog digest")?;
    for (i, m) in members.iter().enumerate() {
        let t = &m["target"];
        if m["member_id"] == member_id
            && t["kind"] == "peer"
            && t["installation_id"] == install
            && t["profile"] == target_profile
        {
            if t["capability_digest"] == pin {
                return Ok(None);
            }
            let mut out = members.to_vec();
            out[i]["target"]["capability_digest"] = json!(pin);
            return Ok(Some(out));
        }
    }
    Err("the room has no such peer member".into())
}
fn index_members(rows: &[Value]) -> Checked<HashMap<String, &Value>> {
    rows.iter()
        .map(|m| {
            Ok((
                m["member_id"]
                    .as_str()
                    .ok_or("missing member_id")?
                    .to_lowercase(),
                m,
            ))
        })
        .collect()
}
pub fn check_member_edit(
    members: &[Value],
    previous: &[Value],
    former: &[Vec<Value>],
    context: &Value,
) -> Checked<()> {
    let proposed = index_members(members)?;
    let retained = index_members(previous)?;
    let mut handles = HashMap::new();
    for (key, &m) in &proposed {
        let old = retained.get(key).copied();
        if old == Some(m) {
            continue;
        }
        if m["target"]["kind"] == "peer" && old.is_none_or(|o| o["target"]["kind"] != "peer") {
            return Err(
                "Adding a Bot from another gateway is only available when creating a room.".into(),
            );
        }
        if let Some(o) = old {
            let mut expected = o.clone();
            expected["target"] = json!({"kind":"local","profile":o["profile"]});
            if !unset(&o["target"]) || expected != *m {
                return Err("Existing member identities must be kept unchanged.".into());
            }
        } else {
            handles.insert(
                m["handle"].as_str().ok_or("missing handle")?.to_lowercase(),
                &m["member_id"],
            );
        }
    }
    if retained
        .iter()
        .any(|(k, o)| o["target"]["kind"] == "peer" && !proposed.contains_key(k))
    {
        return Err("A Bot from another gateway cannot be removed from this room yet.".into());
    }
    if !handles.is_empty() {
        for old in previous.iter().chain(former.iter().flatten()) {
            let handle = old["handle"]
                .as_str()
                .ok_or("missing handle")?
                .to_lowercase();
            if handles
                .get(&handle)
                .is_some_and(|&id| id != &old["member_id"])
            {
                return Err(
                    "A former member's handle cannot be reused for a different Bot.".into(),
                );
            }
            let key = old["member_id"]
                .as_str()
                .ok_or("missing member_id")?
                .to_lowercase();
            if retained.contains_key(&key) {
                continue;
            }
            if let Some(m) = proposed.get(&key) {
                if ["member_id", "profile", "handle"]
                    .iter()
                    .any(|&k| old[k] != m[k])
                    || (!unset(&old["target"]) && old["target"] != m["target"])
                {
                    return Err(
                        "A former member's identity cannot be reused for a different Bot.".into(),
                    );
                }
            }
        }
    }
    if context["routing"] == "lead"
        && !members
            .iter()
            .any(|m| m["member_id"] == context["lead_member_id"])
    {
        return Err("Change the room's lead before removing it.".into());
    }
    Ok(())
}
#[derive(Debug, PartialEq, Eq)]
pub struct AuthoritySpan {
    pub gateway_id: String,
    pub epoch: i64,
    pub from_seq: i64,
}
impl AuthoritySpan {
    pub fn as_mapping(&self) -> Value {
        json!({"gateway_id":self.gateway_id,"epoch":self.epoch,"from_seq":self.from_seq})
    }
}
fn fields(v: &Value, keys: &[&str]) -> Checked<()> {
    if v.as_object()
        .is_none_or(|m| m.len() != keys.len() || keys.iter().any(|&k| !m.contains_key(k)))
    {
        return Err("work record fields are invalid".into());
    }
    Ok(())
}
fn integer(v: &Value, min: i64) -> Checked<i64> {
    bounded_int(v, "work record integer is invalid", min, None)
}
pub fn validate_history(value: &Value, gateway: &str, epoch: i64) -> Checked<Vec<AuthoritySpan>> {
    if value.is_null() {
        return Ok(vec![AuthoritySpan {
            gateway_id: gateway.into(),
            epoch,
            from_seq: 0,
        }]);
    }
    let items = value
        .as_array()
        .filter(|a| (1..=MAX_AUTHORITY_SPANS).contains(&a.len()))
        .ok_or("authority history exceeds its bound or is absent")?;
    let mut spans = Vec::<AuthoritySpan>::new();
    for item in items {
        fields(item, &["gateway_id", "epoch", "from_seq"])
            .map_err(|_| "authority history fields are invalid")?;
        let gateway_id = identifier(&item["gateway_id"], "authority gateway", 128)?;
        if gateway_id != item["gateway_id"] {
            return Err("authority gateway must be canonical".into());
        }
        let generation = integer(&item["epoch"], 1)?;
        let from_seq = integer(&item["from_seq"], 0)?;
        if let Some(last) = spans.last() {
            if generation - 1 != last.epoch || from_seq <= last.from_seq {
                return Err("authority history has a gap or unordered boundary".into());
            }
        } else if generation != 1 || from_seq != 0 {
            return Err("authority history has no verified starting point".into());
        }
        spans.push(AuthoritySpan {
            gateway_id,
            epoch: generation,
            from_seq,
        })
    }
    if spans
        .last()
        .is_none_or(|s| s.gateway_id != gateway || s.epoch != epoch)
    {
        return Err("authority history does not reach the current owner".into());
    }
    Ok(spans)
}
pub fn at_sequence(history: &[AuthoritySpan], seq: i64) -> Checked<&AuthoritySpan> {
    history
        .iter()
        .rev()
        .find(|s| seq >= s.from_seq)
        .ok_or_else(|| "event precedes the known authority history".into())
}
pub fn digest(value: &Value) -> String {
    hash(&value.to_string())
}
fn id(v: &Value) -> Checked<()> {
    if identifier(v, "record identity", 256)? != *v {
        return Err("work record identity is not canonical".into());
    }
    Ok(())
}
fn sha(v: &Value) -> Checked<()> {
    if !v.as_str().is_some_and(|s| is_hex(s, 64)) {
        return Err("work record digest is invalid".into());
    }
    Ok(())
}
fn validate_tasks(tasks: &[Value], seq: i64) -> Checked<()> {
    let mut seen = HashSet::new();
    for task in tasks {
        fields(task, TASK_FIELDS)?;
        for k in ["task_id", "thread_id", "turn_id", "member_id", "profile"] {
            id(&task[k])?
        }
        for k in ["settlement_id", "cancel_id"] {
            if !task[k].is_null() {
                id(&task[k])?
            }
        }
        for k in ["execution_generation", "cancel_generation"] {
            integer(&task[k], 0)?;
        }
        sha(&task["payload_sha256"])?;
        if integer(&task["source_event_seq"], 1)? > seq
            || !PHASES.contains(&task["phase"].as_str().unwrap_or(""))
            || !seen.insert(&task["task_id"])
        {
            return Err("work record task conflicts".into());
        }
    }
    Ok(())
}
fn validate_receipts(record: &Value, receipts: &[Value], v2: bool) -> Checked<()> {
    let mut seen = HashSet::new();
    for r in receipts {
        fields(r, RECEIPT_FIELDS)?;
        for &k in RECEIPT_FIELDS {
            if matches!(k, "authority_epoch" | "execution_generation") {
                integer(&r[k], 1)?;
            } else {
                id(&r[k])?
            }
        }
        if r["room_id"] != record["room_id"]
            || r["authority_gateway_id"] != r["home_install_id"]
            || (!v2
                && (r["home_install_id"] != record["home_install_id"] || r["authority_epoch"] != 1))
        {
            return Err("work record receipt lineage conflicts".into());
        }
        let key: Vec<_> = RECEIPT_FIELDS
            .iter()
            .copied()
            .filter(|k| !matches!(*k, "run_id" | "session_id"))
            .map(|k| &r[k])
            .collect();
        if !seen.insert(key) {
            return Err("work record receipt is duplicated".into());
        }
    }
    Ok(())
}

fn content_digest(r: &Value) -> String {
    let mut body = r.clone();
    if let Some(obj) = body.as_object_mut() {
        obj.remove("revision");
        obj.remove("digest");
    }
    digest(&body)
}
pub fn validate(r: &Value) -> Checked<&Value> {
    let v2 = r["version"] == 2;
    let mut names = FIELDS.to_vec();
    if v2 {
        names.extend(["lineage_sha256", "incompleteness"])
    }
    fields(r, &names)?;
    if !v2 && r["version"] != 1 {
        return Err("work record version is unsupported".into());
    }
    id(&r["room_id"])?;
    id(&r["home_install_id"])?;
    let a = &r["authority"];
    fields(a, &["gateway_id", "epoch"])?;
    let epoch = integer(&a["epoch"], 1)?;
    if a["gateway_id"] != r["home_install_id"] || (!v2 && epoch != 1) {
        return Err("work record authority is unsupported".into());
    }
    if v2 {
        sha(&r["lineage_sha256"])?;
        if r["incompleteness"] != json!(["prior_authority_work_unknown"]) {
            return Err("work record incompleteness is required".into());
        }
    }
    sha(&r["roster_sha256"])?;
    integer(&r["revision"], 1)?;
    fields(&r["history"], &["seq", "event_sha256"])?;
    let seq = integer(&r["history"]["seq"], 0)?;
    sha(&r["history"]["event_sha256"])?;
    if r["limitations"] != json!(LIMITATIONS) {
        return Err("work record limitations are required".into());
    }
    let available = r["availability"] == "available";
    if (!available && r["availability"] != "unavailable")
        || (!r["reason"].is_null()
            && !matches!(
                r["reason"].as_str(),
                Some("task_store_missing" | "unsupported_task" | "bounds_exceeded")
            ))
    {
        return Err("work record availability is invalid".into());
    }
    if available != r["reason"].is_null() {
        return Err("work record availability conflicts".into());
    }
    let tasks = r["tasks"]
        .as_array()
        .filter(|a| a.len() <= MAX_TASKS)
        .ok_or("work record list exceeds its bound")?;
    let receipts = r["receipts"]
        .as_array()
        .filter(|a| a.len() <= MAX_RECEIPTS)
        .ok_or("work record list exceeds its bound")?;
    if !available && (!tasks.is_empty() || !receipts.is_empty()) {
        return Err("unavailable work record must not appear complete".into());
    }
    validate_tasks(tasks, seq)?;
    validate_receipts(r, receipts, v2)?;
    let stop = &r["stop"];
    fields(
        stop,
        &["closing", "revocation_complete", "seq", "cancel_id"],
    )?;
    if !stop["closing"].is_boolean() || !stop["revocation_complete"].is_boolean() {
        return Err("work record closing fact is invalid".into());
    }
    if integer(&stop["seq"], 0)? > seq {
        return Err("work record stop is beyond its prefix".into());
    }
    if !stop["cancel_id"].is_null() {
        id(&stop["cancel_id"])?
    }
    sha(&r["digest"])?;
    if r["digest"] != content_digest(r) {
        return Err("work record content digest conflicts".into());
    }
    if r.to_string().len() > MAX_BYTES {
        return Err("work record exceeds its byte bound".into());
    }
    Ok(r)
}
pub fn roster_digest(members: &Value) -> Checked<String> {
    Ok(hash(&validate_members(members)?.1))
}
pub fn validate_roster(r: &Value, members: &Value) -> Checked<()> {
    if r["roster_sha256"] != roster_digest(members)? {
        return Err("work record roster conflicts".into());
    }
    let roster: HashMap<_, _> = members
        .as_array()
        .unwrap()
        .iter()
        .map(|m| (m.get("member_id").unwrap_or(&m["profile"]), m))
        .collect();
    for task in r["tasks"].as_array().ok_or("invalid tasks")? {
        if roster
            .get(&task["member_id"])
            .is_none_or(|m| m["profile"] != task["profile"])
        {
            return Err("work record task target conflicts".into());
        }
    }
    for rc in r["receipts"].as_array().ok_or("invalid receipts")? {
        let target = &roster
            .get(&rc["member_id"])
            .ok_or("work record receipt target conflicts")?["target"];
        if target["kind"] != "peer"
            || target["installation_id"] != rc["target_install_id"]
            || target["profile"] != rc["target_profile"]
        {
            return Err("work record receipt target conflicts".into());
        }
    }
    Ok(())
}
pub fn retained_fields(table: &str) -> Vec<&'static str> {
    let mut names = vec!["room_id", "revision", "digest", "record_json"];
    if table == INVALID_TABLE {
        names.extend([
            "source_table",
            "target_install_id",
            "route_generation",
            "status",
        ])
    } else {
        names.extend(["producer_gateway_id", "producer_epoch"])
    }
    names
}
pub fn scope(r: &Value) -> (&Value, &Value, &Value) {
    (
        &r["room_id"],
        &r["authority"]["gateway_id"],
        &r["authority"]["epoch"],
    )
}
pub fn validate_stored(row: &Value) -> Checked<Value> {
    let error = "stored work evidence is invalid";
    let r: Value =
        serde_json::from_str(row["record_json"].as_str().ok_or(error)?).map_err(|_| error)?;
    validate(&r).map_err(|_| error)?;
    if row.get("disposition").is_none()
        || row["disposition"] == "invalid"
        || scope(&r)
            != (
                &row["room_id"],
                &row["producer_gateway_id"],
                &row["producer_epoch"],
            )
        || r["revision"] != row["revision"]
        || r["digest"] != row["digest"]
    {
        return Err(error.into());
    }
    Ok(r)
}
pub fn validate_provenance(r: &Value, spans: &[AuthoritySpan]) -> Checked<()> {
    for t in r["tasks"].as_array().ok_or("invalid tasks")? {
        at_sequence(spans, integer(&t["source_event_seq"], 1)?)?;
    }
    for rc in r["receipts"].as_array().ok_or("invalid receipts")? {
        if !spans.iter().any(|s| {
            s.gateway_id == rc["home_install_id"]
                && s.gateway_id == rc["authority_gateway_id"]
                && rc["authority_epoch"] == s.epoch
        }) {
            return Err("work record receipt has no original authority span".into());
        }
    }
    Ok(())
}

crate::native::records::record! {
    AuthoritySpan {
        gateway_id,
        epoch,
        from_seq,
    }
}

crate::native::failure::named! {
    WorkRecordError: ["ValueError", "Exception"],
    InvalidStoredWorkRecord: ["WorkRecordError", "ValueError", "Exception"],
    WorkRecordCapacityError: ["WorkRecordError", "ValueError", "Exception"],
    WorkRecordPrefixError: ["WorkRecordError", "ValueError", "Exception"],
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn event_scope_and_actor() {
        assert_eq!(
            compact_json(&json!("🌸日"), true),
            r#""\ud83c\udf38\u65e5""#
        );
        assert_eq!(room_tool_name("mcp__local__get"), "mcp__get");
        assert_eq!(
            room_tool_name(&format!("mcp__{}_12345678", "a".repeat(50))),
            "mcp__tool"
        );
        let user = json!({"kind":"user","id":" f ","display_name":" あ "});
        assert_eq!(
            validate_actor(&user, "message.user").unwrap().0,
            json!({"kind":"user","id":"f","display_name":"あ"})
        );
        assert!(validate_actor(&user, "authority.lost").is_err());
        assert!(room_grant_scope_key(&json!({"room_id":"r"})).is_err());
    }
    #[test]
    fn edits_preserve_seats() {
        let seat = json!({"member_id":"u","handle":"test","profile":"p"});
        let mut next = seat.clone();
        next["target"] = json!({"kind":"local","profile":"p"});
        let ctx = validate_context("  会議 \n A ", "", "lead", " u ").unwrap();
        assert_eq!(ctx["purpose"], "会議 A");
        let prev = [seat];
        assert!(check_member_edit(&[next.clone()], &prev, &[], &ctx).is_ok());
        assert!(check_member_edit(&[], &prev, &[], &ctx).is_err());
        next["member_id"] = json!("new");
        assert!(check_member_edit(&[next], &[], &[prev.to_vec()], &Value::Null).is_err());
    }
    #[test]
    fn contiguous_page_and_authority() {
        let e = json!({"event_id":"e","kind":"message.user","payload":null,"actor":{},"seq":5});
        let mut page = json!({"authority":{"gateway_id":"g","epoch":1},"events":[e,e]});
        assert!(validate_page(&page).is_err());
        page["events"][1]["seq"] = json!(6);
        validate_page(&page).unwrap();
        let mut history = json!([{"gateway_id":"a","epoch":1,"from_seq":0},{"gateway_id":"g","epoch":2,"from_seq":6}]);
        let spans = validate_history(&history, "g", 2).unwrap();
        assert_eq!(at_sequence(&spans, 5).unwrap().gateway_id, "a");
        assert_eq!(at_sequence(&spans, 6).unwrap().gateway_id, "g");
        history[1]["epoch"] = json!(3);
        assert!(validate_history(&history, "g", 3).is_err());
    }
    fn record() -> Value {
        let mut r = json!({"version":1,"room_id":"r","home_install_id":"a","authority":{"gateway_id":"a","epoch":1},"roster_sha256":roster_digest(&json!([])).unwrap(),"history":{"seq":3,"event_sha256":"a".repeat(64)},"revision":1,"availability":"available","reason":null,"tasks":[],"receipts":[],"stop":{"closing":false,"revocation_complete":false,"seq":0,"cancel_id":null},"limitations":LIMITATIONS});
        r["digest"] = json!(content_digest(&r));
        r
    }
    #[test]
    fn stored_evidence() {
        let mut r = record();
        let mut row = json!({"room_id":"r","record_json":r.to_string(),"producer_gateway_id":"a","producer_epoch":1,"revision":1,"digest":r["digest"],"disposition":"valid"});
        assert_eq!(validate_stored(&row).unwrap(), r);
        row["producer_epoch"] = json!(2);
        assert!(validate_stored(&row).is_err());
        r["history"]["seq"] = json!(4);
        assert!(validate(&r).is_err());
        r["version"] = json!(2);
        r["authority"]["epoch"] = json!(2);
        r["lineage_sha256"] = json!("b".repeat(64));
        r["incompleteness"] = json!(["prior_authority_work_unknown"]);
        r["digest"] = json!(content_digest(&r));
        validate(&r).unwrap();
        r["stop"]["seq"] = json!(5);
        r["digest"] = json!(content_digest(&r));
        assert!(validate(&r).is_err());
    }
    #[test]
    fn reject_duplicate_tasks_and_unverified_receipts() {
        let mut r = record();
        let task = json!({"task_id":"t","thread_id":"a","turn_id":"b","source_event_seq":2,"payload_sha256":"0".repeat(64),"member_id":"m","profile":"p","execution_generation":1,"cancel_generation":0,"phase":"queued","settlement_id":null,"cancel_id":null});
        r["tasks"] = json!([task, task]);
        r["digest"] = json!(content_digest(&r));
        assert!(validate(&r).is_err());
        r["tasks"] = json!([task]);
        r["digest"] = json!(content_digest(&r));
        validate(&r).unwrap();
        assert!(validate_roster(&r, &json!([])).is_err());
        let receipt = json!({"room_id":"r","home_install_id":"a","authority_gateway_id":"a","authority_epoch":1,"member_id":"m","target_install_id":"g","target_profile":"p","task_id":"t","execution_generation":1,"run_id":"r","session_id":"s"});
        r["receipts"] = json!([receipt]);
        r["digest"] = json!(content_digest(&r));
        validate(&r).unwrap();
        assert!(validate_provenance(&r, &validate_history(&Value::Null, "b", 1).unwrap()).is_err());
        r["receipts"] = json!([receipt, receipt]);
        r["digest"] = json!(content_digest(&r));
        assert!(validate(&r).is_err());
    }
}
