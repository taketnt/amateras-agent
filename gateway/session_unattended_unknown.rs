//! Resolve only entire lost executions. A detached owner or any interactive input blocks settlement.
use crate::persistence::{
    authority::{
        admissions::{AdmissionRecord, AdmissionRepository, AdmissionStatus, ResultRow},
        vocabulary::CRON_PRINCIPAL_ID,
    },
    core::errors::PersistenceError,
};
use std::collections::{BTreeMap, BTreeSet};

pub const AUTOMATION_INTERRUPTED_NOTICE:&str="An automated delivery was interrupted and was not run again. Some actions may already have run. Verify their effects.";
pub const LOST_CHAT_TURN_NOTICE:&str="An earlier request in this chat was interrupted before Amateras finished it. It will not be run again. Check which actions ran before sending another request.";
pub const NOTICE_SEND_TIMEOUT_S: u64 = 60;
pub const NOTICE_SHUTDOWN_GRACE_S: u64 = 5;
pub fn is_unattended(row: &AdmissionRecord) -> bool {
    let p = &row.payload;
    row.principal_id == CRON_PRINCIPAL_ID
        || row.principal_id.starts_with("automation:")
        || p.contains_key("local_automation_v1")
        || p.contains_key("kanban_card_v1")
        || p.get("native_text_v1")
            .is_some_and(|v| v.get("automation").is_some() || v.get("webhook_delivery").is_some())
}
pub fn is_chat_message(row: &AdmissionRecord) -> bool {
    row.payload.contains_key("native_text_v1") && !row.request_id.starts_with("hosted:")
}
pub fn is_room_member_turn(row: &AdmissionRecord) -> bool {
    row.request_id.starts_with("hosted:")
        || row.principal_id == "api"
            && row
                .payload
                .get("api_turn_v1")
                .is_some_and(|v| v["settings"]["room_dispatch"].is_object())
}
fn untold(row: &AdmissionRecord) -> bool {
    is_unattended(row) || is_room_member_turn(row)
}
#[derive(Default)]
pub struct Recovery {
    pub settled: usize,
    pub release_media: Vec<String>,
    pub blocked: Vec<String>,
    /// Deliver only through a freshly authorized route, preserving private reply scope.
    pub notices: Vec<(AdmissionRecord, &'static str)>,
}
fn resolve(
    repo: &impl AdmissionRepository,
    epoch: i64,
    records: Vec<AdmissionRecord>,
    held: &BTreeSet<String>,
    startup: bool,
) -> ResultRow<Recovery> {
    let mut groups = BTreeMap::<_, Vec<AdmissionRecord>>::new();
    let mut out = Recovery::default();
    for r in records
        .into_iter()
        .filter(|r| r.status == AdmissionStatus::Unknown)
    {
        groups
            .entry((r.target_session_id.clone(), r.owner_epoch, r.generation))
            .or_default()
            .push(r);
    }
    for ((_, owner, generation), mut group) in groups {
        group.sort_by_key(|r| r.seq);
        let chat = group.iter().find(|r| !untold(r));
        if owner.is_none()
            || generation.is_none()
            || startup && chat.is_some()
            || group
                .iter()
                .any(|r| held.contains(&r.admission_id) || !(untold(r) || is_chat_message(r)))
        {
            out.blocked
                .extend(group.iter().map(|r| r.admission_id.clone()));
            continue;
        }
        let notice = if chat.is_some() {
            LOST_CHAT_TURN_NOTICE
        } else {
            AUTOMATION_INTERRUPTED_NOTICE
        };
        let first = &group[0];
        match repo.resolve_unknown(
            epoch,
            &first.admission_id,
            generation.unwrap(),
            Some(notice),
            None,
            chat.is_some(),
        ) {
            Ok(record) => {
                out.settled += 1;
                out.release_media
                    .extend(group.iter().map(|r| r.admission_id.clone()));
                if record.outcome.as_deref() == Some("interrupted") {
                    if let Some(r) = chat {
                        out.notices.push((r.clone(), notice));
                    }
                }
            }
            Err(PersistenceError::AuthorityRefusal(_)) => out
                .blocked
                .extend(group.iter().map(|r| r.admission_id.clone())),
            Err(e) => return Err(e),
        }
    }
    Ok(out)
}
pub fn settle_recovered_unattended(
    repo: &impl AdmissionRepository,
    epoch: i64,
    detached_holds: &BTreeSet<String>,
) -> ResultRow<Recovery> {
    resolve(repo, epoch, repo.list_unknown()?, detached_holds, true)
}
pub fn settle_unattended_unknown(
    repo: &impl AdmissionRepository,
    epoch: i64,
    sid: &str,
    detached_holds: &BTreeSet<String>,
) -> ResultRow<Recovery> {
    resolve(repo, epoch, repo.list(sid, false)?, detached_holds, false)
}
pub fn unknown_admission_current(repo: &impl AdmissionRepository, sid: &str) -> ResultRow<bool> {
    Ok(repo
        .list(sid, false)?
        .iter()
        .any(|r| r.status == AdmissionStatus::Unknown))
}

crate::hermes_cli::config::readers! {
    Settings {
        room_dispatch,
    }
}

crate::native::inputs::fields! {
    Payload {
        native_text_v1 || {},
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Row {
        payload || {},
        request_id || "",
    }
}

crate::native::inputs::required! {
    Hold {
        admission_id,
    }
    Row {
        admission_id,
        generation,
        owner_epoch,
        payload,
        target_session_id,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Native {
        automation ["automation"],
        webhook_delivery ["webhook_delivery"],
    }
    Payload {
        kanban_card_v1 ["kanban_card_v1"],
        local_automation_v1 ["local_automation_v1"],
        native_text_v1 ["native_text_v1"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Settings {
        room_dispatch,
    }
}

crate::native::inputs::checks! {
    Row {
        principal_id_is_api ["principal_id"] eq => "api",
    }
}
