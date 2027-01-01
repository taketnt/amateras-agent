//! Validate a contiguous prefix, then claim the same IDs under the repository fence.
use super::{
    session_claim_return::{return_unstamped, LiveClaim},
    session_queue_hold::QueueHold,
};
use crate::{
    persistence::{authority::admissions::*, core::errors::AuthorityRefusal},
    session_rules::{
        automation::automation_descriptor,
        display_kinds::{identity_producer, NOTICE_PRODUCERS},
    },
};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
pub trait BatchPolicy {
    fn local(&self) -> bool;
    fn api_server(&self) -> bool;
    fn watched(&self) -> bool;
    fn closed_by_user(&self) -> bool;
    fn viewer(&self, row: &AdmissionRecord) -> bool;
    /// Validate profile, route, adapter, private lane, attachments and operator permissions.
    fn validate(&self, row: &AdmissionRecord) -> bool;
    fn anchor_and_privacy(&self, row: &AdmissionRecord) -> Option<Value>;
    fn media_allowed(&self, total: u64) -> bool;
    fn refresh_resume(&self, _row: &AdmissionRecord, _token: &Value) -> Option<String> {
        None
    }
}
fn kind(policy: &impl BatchPolicy, r: &AdmissionRecord, p: &Value) -> Option<(bool, Value)> {
    let text = p["text"].as_str()?;
    let native = &p["native_text_v1"];
    if let Some(d) = automation_descriptor(p) {
        let producer = identity_producer(d["identity"].as_str()?)?;
        if !matches!(
            producer.as_str(),
            "async_delegation"
                | "completion"
                | "watch_match"
                | "watch_disabled"
                | "cron"
                | "kanban-wake"
                | "plugin-card"
        ) {
            return None;
        }
        if policy.local()
            && !policy.watched()
            && d["resumes_parent"] != true
            && d["wakes_parent"] != true
        {
            return None;
        }
        return Some((
            true,
            json!([
                r.principal_id,
                d["turn_author"],
                d["private_to"],
                native["source"],
                native["private_reply"]
            ]),
        ));
    }
    if text.trim_start().starts_with('/') {
        return None;
    }
    if policy.local() {
        let cli = &p["cli_turn_v1"];
        let display = &p["display_v1"];
        if !policy.viewer(r)
            || p["finite"] == true
            || p["unattended"] == true
            || p["amateras_launched"] == true
            || p.get("kanban_card_v1").is_some()
            || !display["kind"].is_null()
            || !display["reply_to"].is_null()
            || cli.get("model_override").is_some()
            || cli["observe_computer"] == true
        {
            return None;
        }
        Some((
            false,
            json!([
                r.principal_id,
                p["local_operator_v1"],
                p["surface_v1"],
                cli["turn_author"],
                cli["clarify_batch"]
            ]),
        ))
    } else {
        if ["media", "message_type", "webhook_delivery"]
            .iter()
            .any(|k| native.get(*k).is_some())
        {
            return None;
        }
        let mut context = native.as_object()?.clone();
        context.remove("timestamp");
        let mut event = context.remove("event")?.as_object()?.clone();
        event.remove("message_id");
        event.remove("platform_update_id");
        let anchor = policy.anchor_and_privacy(r)?;
        Some((false, json!([r.principal_id, anchor, context, event])))
    }
}
pub fn ready_batch<'a>(
    policy: &impl BatchPolicy,
    hold: &QueueHold,
    pending: &'a [AdmissionRecord],
) -> Vec<&'a AdmissionRecord> {
    let mut rows: Vec<_> = pending
        .iter()
        .filter(|r| r.status == AdmissionStatus::Queued)
        .collect();
    if rows.len() < 2
        || policy.api_server()
        || rows.iter().any(|r| r.intent == AdmissionIntent::Redirect)
    {
        return vec![];
    }
    rows.sort_by_key(|r| r.seq);
    let mut keys = BTreeMap::new();
    let mut batch = Vec::new();
    let mut total = 0u64;
    let session = rows[0].target_session_id.clone();
    'outer: for r in rows {
        if r.target_session_id != session || hold.is_held(&r.request_id) || !policy.validate(r) {
            break;
        }
        let p = Value::Object(r.payload.clone());
        let Some((name, key)) = kind(policy, r, &p) else {
            break;
        };
        if !keys.contains_key(&name)
            && !keys.is_empty()
            && (!policy.local() || (!policy.watched() && policy.closed_by_user()))
        {
            break;
        }
        if keys.insert(name, key.clone()).is_some_and(|old| old != key) {
            break;
        }
        if let Some(a) = p.get("attachments_v1") {
            let (Some(media), Some(types)) = (a["media"].as_array(), a["media_types"].as_array())
            else {
                break;
            };
            if media.len() != types.len() {
                break;
            }
            for m in media {
                let Some(size) = m["size"].as_u64().and_then(|n| total.checked_add(n)) else {
                    break 'outer;
                };
                if !policy.media_allowed(size) {
                    break 'outer;
                }
                total = size;
            }
        }
        batch.push(r);
    }
    if batch.len() < 2 {
        vec![]
    } else {
        batch
    }
}
pub struct Compiled {
    pub payload: Value,
    pub batch_ids: Vec<String>,
    pub goal_reply: Vec<(i64, String)>,
    pub submission_ids: Vec<String>,
}
pub fn compile_claim(policy: &impl BatchPolicy, rows: &[&AdmissionRecord]) -> ResultRow<Compiled> {
    let bad = || AuthorityRefusal::new("invalid_params");
    if rows.is_empty() {
        return Err(bad().into());
    }
    let mut payloads = Vec::new();
    for r in rows {
        let mut p = Value::Object(r.payload.clone());
        let original = p["text"].as_str().ok_or_else(bad)?.to_owned();
        if let Some(token) = p["cli_turn_v1"].get("goal_resume") {
            let text = policy
                .refresh_resume(r, token)
                .ok_or_else(|| AuthorityRefusal::new("stale_goal_resume"))?;
            let cli = p["cli_turn_v1"].as_object_mut().ok_or_else(bad)?;
            cli.remove("goal_resume");
            if let Some(suffix) = cli
                .get("api_text")
                .and_then(Value::as_str)
                .and_then(|s| s.strip_prefix(&original))
            {
                let updated = json!(format!("{text}{suffix}"));
                cli.insert("api_text".into(), updated);
            }
            p["text"] = json!(text);
        }
        payloads.push(p);
    }
    let prompts: Vec<_> = (0..rows.len())
        .filter(|&i| automation_descriptor(&payloads[i]).is_none())
        .collect();
    let mut payload = payloads[prompts.first().copied().unwrap_or(0)].clone();
    if !payload["cli_turn_v1"].is_null() && !payload["cli_turn_v1"].is_object() {
        return Err(bad().into());
    }
    let mixed = !prompts.is_empty() && prompts.len() != rows.len();
    let mut notes = BTreeMap::new();
    let mut media = Vec::new();
    let mut types = Vec::new();
    let mut api = false;
    let mut goal_reply = Vec::new();
    let mut submission_ids = Vec::new();
    for &i in &prompts {
        let p = &payloads[i];
        let row = rows[i];
        goal_reply.push((row.seq, p["text"].as_str().ok_or_else(bad)?.to_owned()));
        if policy.viewer(row) {
            submission_ids.push(row.request_id.clone());
        }
        api |= p["cli_turn_v1"].get("api_text").is_some();
        if let Some(a) = p.get("attachments_v1") {
            let first = media.len() + 1;
            media.extend_from_slice(a["media"].as_array().ok_or_else(bad)?);
            types.extend_from_slice(a["media_types"].as_array().ok_or_else(bad)?);
            if first <= media.len() && prompts.len() > 1 {
                let names = (first..=media.len())
                    .map(|n| format!("image {n}"))
                    .collect::<Vec<_>>()
                    .join(", ");
                notes.insert(i, format!("\n[Attached to this message: {names}]"));
            }
        }
    }
    if media.len() != types.len() {
        return Err(bad().into());
    }
    if types
        .iter()
        .any(|v| !v.as_str().is_some_and(|s| s.starts_with("image/")))
    {
        notes.clear();
    }
    let join = |api: bool| {
        payloads
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let mut text = String::new();
                if mixed {
                    text.push_str(if automation_descriptor(p).is_some() {
                        "[Internal notification, not user input]\n"
                    } else {
                        "[User message]\n"
                    });
                }
                text.push_str(
                    if api {
                        p["cli_turn_v1"]["api_text"].as_str()
                    } else {
                        None
                    }
                    .or_else(|| p["text"].as_str())
                    .unwrap_or(""),
                );
                if let Some(note) = notes.get(&i) {
                    text.push_str(note)
                }
                text
            })
            .collect::<Vec<_>>()
            .join("\n\n")
    };
    if rows.len() > 1 {
        payload["text"] = json!(join(false));
        if api {
            payload["cli_turn_v1"]["api_text"] = json!(join(true));
        }
        if !media.is_empty() {
            payload["attachments_v1"] = json!({"media":media,"media_types":types});
        }
        if prompts.is_empty() {
            let ds: Vec<_> = payloads.iter().filter_map(automation_descriptor).collect();
            let mut ids = BTreeSet::new();
            for d in &ds {
                if let Some(v) = d["identities"].as_array() {
                    for id in v {
                        ids.insert(id.as_str().ok_or_else(bad)?);
                    }
                } else {
                    ids.insert(d["identity"].as_str().ok_or_else(bad)?);
                }
            }
            let d = if payload["local_automation_v1"].is_object() {
                &mut payload["local_automation_v1"]
            } else {
                &mut payload["native_text_v1"]["automation"]
            };
            d["identities"] = json!(ids);
            if d.get("display_kind").is_some() {
                d["display_text"] = json!(format!("{} background results", ids.len()));
            }
            if ds
                .iter()
                .any(|v| v["notification_category"] != "diagnostic")
            {
                d.as_object_mut()
                    .ok_or_else(bad)?
                    .remove("notification_category");
            }
            if ds.iter().any(|v| {
                !v["presentation"]
                    .as_str()
                    .map(|s| s == "notice")
                    .unwrap_or_else(|| {
                        identity_producer(v["identity"].as_str().unwrap_or(""))
                            .is_some_and(|p| NOTICE_PRODUCERS.contains(&p.as_str()))
                    })
            }) {
                d["presentation"] = json!("user");
            }
            for k in ["resumes_parent", "wakes_parent"] {
                if ds.iter().any(|v| v[k] == true) {
                    d[k] = json!(true);
                }
            }
            if ds
                .iter()
                .any(|v| v["resumes_parent"] == true && v["wakes_parent"] != true)
            {
                d.as_object_mut().ok_or_else(bad)?.remove("wakes_parent");
            }
        }
    }
    Ok(Compiled {
        payload,
        batch_ids: rows
            .iter()
            .skip(1)
            .map(|r| r.admission_id.clone())
            .collect(),
        goal_reply,
        submission_ids,
    })
}
pub fn unknown_group(
    repo: &impl AdmissionRepository,
    sid: &str,
    id: &str,
    generation: i64,
) -> ResultRow<Vec<AdmissionRecord>> {
    let mut rows = repo.list(sid, false)?;
    rows.retain(|r| r.status == AdmissionStatus::Unknown && r.generation == Some(generation));
    let Some(epoch) = rows
        .iter()
        .find(|r| r.admission_id == id)
        .map(|r| r.owner_epoch)
    else {
        return Ok(vec![]);
    };
    rows.retain(|r| r.owner_epoch == epoch);
    Ok(rows)
}
pub fn claim_ready(
    repo: &impl AdmissionRepository,
    epoch: i64,
    live: &mut LiveClaim,
    hold: &mut QueueHold,
    policy: &impl BatchPolicy,
    gate: AdmissionGate<'_>,
) -> ResultRow<Option<(Box<ClaimedAdmission>, Compiled)>> {
    let mut rows = repo.list(&live.session_id, true)?;
    rows.sort_by_key(super::session_queue_hold::queue_order);
    let Some(first) = super::session_queue_hold::next_queued(&rows) else {
        return Ok(None);
    };
    if hold.drain_holds_head(repo, &live.session_id, Some(first))? || !policy.validate(first) {
        return Ok(None);
    }
    let mut batch = ready_batch(policy, hold, &rows);
    if batch.is_empty() {
        batch.push(first)
    }
    let compiled = compile_claim(policy, &batch)?;
    let Claim::Claimed(claim) = repo.claim(
        epoch,
        &live.session_id,
        gate,
        Head::Exact(&first.admission_id),
        &compiled.batch_ids,
    )?
    else {
        return Ok(None);
    };
    let refusal = raise_gate(gate).err();
    if refusal.is_some()
        || std::iter::once(&*claim)
            .chain(&claim.batch)
            .any(|c| hold.is_held(&c.record.request_id))
    {
        if !return_unstamped(repo, live, &claim, epoch)? {
            return Err(AuthorityRefusal::new("admission_conflict").into());
        }
        if let Some(e) = refusal {
            return Err(e.into());
        }
        return Ok(None);
    }
    live.returned_generation = None;
    Ok(Some((claim, compiled)))
}

crate::native::inputs::fields! {
    Payload {
        attachments_v1,
        cli_turn_v1 => {},
        display_v1 || {},
        finite,
        local_operator_v1,
        surface_v1,
        unattended,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Row {
        batch_ids,
        intent,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Descriptor {
        resumes_parent,
        wakes_parent,
    }
    Display {
        kind,
        reply_to,
    }
}

crate::native::inputs::required! {
    Descriptor {
        identity,
    }
    Item {
        size,
    }
    Media {
        media,
    }
    Merged {
        identities,
    }
    Native {
        event,
    }
    Payload {
        text,
    }
    Prepared {
        admission_id,
        goal_reply,
        payload,
        submission_ids,
    }
    Row {
        admission_id,
        goal_reply,
        payload,
        principal_id,
        request_id,
        seq,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Cli {
        model_override ["model_override"],
    }
    Merged {
        display_kind ["display_kind"],
    }
    Native {
        media ["media"],
        message_type ["message_type"],
        webhook_delivery ["webhook_delivery"],
    }
    Payload {
        kanban_card_v1 ["kanban_card_v1"],
    }
    Row {
        goal_reply ["goal_reply"],
        seq ["seq"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Descriptor {
        resumes_parent_or_wakes_parent ["resumes_parent", "wakes_parent"],
    }
    Payload {
        finite_or_unattended ["finite", "unattended"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cli {
        api_text,
        clarify_batch,
        observe_computer,
    }
}

crate::native::inputs::edits! {
    Cli {
        pop_goal_resume remove ["goal_resume"] => null,
    }
    Merged {
        pop_notification_category remove ["notification_category"] => null,
        pop_wakes_parent remove ["wakes_parent"] => null,
    }
    Payload {
        setdefault_cli_turn_v1 insert ["cli_turn_v1"] => {},
    }
}

crate::native::inputs::assign! {
    Cli {
        set_api_text ["api_text"],
    }
    Merged {
        set_display_text ["display_text"],
        set_identities ["identities"],
        set_presentation ["presentation"] => "user",
    }
    Payload {
        set_attachments_v1 ["attachments_v1"],
        set_text ["text"],
    }
    Row {
        set_payload ["payload"],
    }
}

crate::native::inputs::checks! {
    Display {
        has_reply_to ["reply_to"] truthy,
    }
    Payload {
        has_attachments_v1 ["attachments_v1"] truthy,
    }
    Row {
        has_batch_ids ["batch_ids"] truthy,
    }
}
