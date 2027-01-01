//! Read-only cross-profile wait status from the host's approved local roster.
use super::{
    session_bot_mailbox::Mailbox,
    session_contract::{AuthorityRefusal, SessionActor},
    session_controls::{denied, fields, ControlResult},
};
use crate::persistence::authority::admissions::AdmissionRepository;
use serde_json::{json, Value};
pub const METHOD: &str = "bot_delivery.list";
pub type LiveState = (Option<String>, Option<String>);
pub fn target_live_state(
    repo: &impl AdmissionRepository,
    record: &Value,
    waiting: impl FnOnce(&str) -> Vec<String>,
) -> ControlResult<LiveState> {
    let sid = record["session_id"].as_str().unwrap_or_default();
    let id = ["retry_admission_id", "admission_id"]
        .into_iter()
        .find_map(|k| record[k].as_str().filter(|s| !s.is_empty()));
    let status = match id {
        Some(key) => repo
            .get(key)
            .map_err(|_| AuthorityRefusal::new("storage_unavailable"))?
            .filter(|row| row.target_session_id == sid)
            .map(|row| row.status.as_str().to_owned()),
        None => None,
    };
    let kind = if sid.is_empty() {
        None
    } else {
        waiting(sid).into_iter().next()
    };
    Ok((status, kind))
}
fn preview(message: &str) -> String {
    let body = message
        .split_once("): ")
        .filter(|(head, _)| head.starts_with("Message from "))
        .map_or(message, |(_, v)| v);
    let value = body.split_whitespace().collect::<Vec<_>>().join(" ");
    if value.chars().count() > 140 {
        value.chars().take(139).chain(['…']).collect()
    } else {
        value
    }
}
pub struct Teammate<'a> {
    pub name: &'a str,
    pub handle: &'a str,
    pub mailbox: &'a Mailbox<'a>,
}
#[allow(clippy::too_many_arguments)]
pub fn bot_delivery_list(
    actor: &SessionActor,
    profile_id: &str,
    sender: &str,
    serving: bool,
    params: &Value,
    roster: &[Teammate<'_>],
    now: f64,
    mut live: impl FnMut(&str, &Value) -> ControlResult<LiveState>,
) -> ControlResult {
    if !serving {
        return Err(AuthorityRefusal::new("runtime_draining"));
    }
    if actor.profile_id != profile_id
        || actor.subject.is_empty()
        || sender.is_empty()
        || !actor.capabilities.contains("session:read")
    {
        return Err(denied());
    }
    fields(params, &["profile"])?;
    let mut rows = vec![];
    let author = format!("bot:{sender}");
    for target in roster {
        if target.name == sender {
            continue;
        }
        let (receipts, _) = target
            .mailbox
            .scan_receipts()
            .map_err(AuthorityRefusal::new)?;
        for receipt in receipts {
            let record = receipt.value;
            if record["author"]["id"] != author {
                continue;
            }
            let status = record["status"].as_str().unwrap_or_default();
            let (admission, waiting) = match status {
                "failed" | "cancelled" | "ambiguous" if now - receipt.updated <= 86400.0 => {
                    (None, None)
                }
                "queued" | "claimed" | "canonical" => live(target.name, &record)?,
                _ => continue,
            };
            let state = match (status, admission.as_deref()) {
                ("failed" | "cancelled" | "ambiguous", _) | (_, Some("unknown")) => "failed",
                (_, Some("started")) if waiting.as_ref().is_some_and(|s| !s.is_empty()) => {
                    "waiting_on_you"
                }
                (_, Some("started")) => "working",
                (_, Some("queued")) => "queued",
                (_, Some("terminal")) | ("claimed", _) => "claimed",
                _ => "queued",
            };
            let mut row = json!({"target":target.name,"target_handle":target.handle,"delivery_id":record["delivery_id"],
                "since":receipt.updated,"state":state,"preview":preview(record["message"].as_str().unwrap_or_default())});
            if state == "waiting_on_you" {
                row["waiting_on"] = json!(waiting)
            }
            if state == "failed" {
                row["reason"] = json!(if status == "ambiguous"
                    || admission.as_deref() == Some("unknown")
                {
                    "unknown_outcome"
                } else {
                    record["reason"]
                        .as_str()
                        .filter(|s| !s.is_empty())
                        .unwrap_or(if status == "cancelled" {
                            "cancelled"
                        } else {
                            "unknown"
                        })
                });
                if let Some(e) = record["error"].as_str().filter(|v| !v.is_empty()) {
                    row["error"] = json!(e.chars().take(500).collect::<String>())
                }
            }
            rows.push(row);
        }
    }
    rows.sort_by(|a, b| {
        b["since"]
            .as_f64()
            .partial_cmp(&a["since"].as_f64())
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    Ok(json!({"sender":sender,"deliveries":rows}))
}

crate::native::inputs::fields! {
    @module result_inputs;
    Record {
        admission_id || "",
        retry_admission_id,
        session_id || "",
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Record {
        retry_admission_id_or_admission_id ["retry_admission_id", "admission_id"],
    }
}
