//! Retry persistence, never the model or its side effects.
use super::{
    session_bot_outcome::intentional_silence,
    session_events::SessionEvents,
    session_unattended_unknown::{is_unattended, AUTOMATION_INTERRUPTED_NOTICE},
};
use crate::persistence::{
    authority::admissions::{
        AdmissionRecord, AdmissionRepository, AdmissionStatus, ResultRow, Settle, SteerTransfers,
        Transition,
    },
    core::errors::{AuthorityRefusal, PersistenceError},
};
use serde_json::{json, Value};
use std::time::Duration;
pub const RESTART_INTERRUPT_NOTICE:&str="Gateway restarting. This turn was interrupted and will not be run again. Check its effects before resending.";
pub const SHUTDOWN_INTERRUPT_NOTICE:&str="Gateway shutting down. This turn was interrupted and will not be run again. Check its effects before resending.";
pub fn owner_stop_notice(
    row: &AdmissionRecord,
    captured: &Value,
    outcome: &str,
) -> Option<&'static str> {
    if outcome != "interrupted" {
        return None;
    }
    let notice = match captured["result"]["interrupt_message"].as_str()? {
        "Gateway restarting" => RESTART_INTERRUPT_NOTICE,
        "Gateway shutting down" => SHUTDOWN_INTERRUPT_NOTICE,
        _ => return None,
    };
    Some(if is_unattended(row) {
        AUTOMATION_INTERRUPTED_NOTICE
    } else {
        notice
    })
}
pub fn gateway_refusal_boundary(captured: &Value, outcome: &str) -> Option<Value> {
    let r = &captured["result"];
    if outcome != "failed" || !r["error_surface"].is_object() || r["error"].as_str()?.is_empty() {
        return None;
    }
    Some(json!({"error":r["error"],"error_surface":r["error_surface"]}))
}
pub fn completion_payload(
    row: &AdmissionRecord,
    outcome: &str,
    response: Option<&str>,
    captured: &Value,
) -> Value {
    let r = &captured["result"];
    let status = match outcome {
        "completed" => "complete",
        "interrupted" => "interrupted",
        _ => "error",
    };
    let mut out = json!({"admission_id":row.admission_id,"outcome":if outcome=="interrupted"{"cancelled"}else{outcome},"status":status});
    let mut text = response.map(str::to_owned);
    if r["silenced"] == true {
        text = Some(String::new())
    }
    if r["error_surface"].is_object() {
        out["error_surface"] = r["error_surface"].clone();
    }
    if r["local_viewer"] == true {
        if text.is_none() && r["_notification_reply_muted"] != true {
            text = r["final_response"]
                .as_str()
                .filter(|s| !s.is_empty() && !intentional_silence(s))
                .map(str::to_owned);
        }
        for k in ["response_previewed", "response_transformed"] {
            if r[k] == true {
                out[k] = json!(true);
            }
        }
        for k in ["warning", "failure_reason", "unsaved"] {
            if r[k]
                .as_str()
                .is_some_and(|s| k == "unsaved" || !s.is_empty())
            {
                out[k] = r[k].clone();
            }
        }
        if let Some(reasoning) = r["last_reasoning"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            out["reasoning"] = json!(reasoning);
        }
        if let (Some(body), Some(footer)) = (
            text.as_mut().filter(|s| !s.is_empty()),
            r["runtime_footer"].as_str().filter(|s| !s.is_empty()),
        ) {
            let suffix = format!("\n\n{footer}");
            if !body.ends_with(&suffix) {
                body.push_str(&suffix);
            }
            out["runtime_footer"] = json!(footer);
        }
    }
    if text
        .as_deref()
        .is_some_and(|s| Some(s) == r["stored_notice"].as_str())
    {
        text = Some(String::new());
    }
    if text.as_ref().is_some_and(|s| !s.is_empty()) && r["response_reused"] == true {
        out["response_reused"] = json!(true);
    }
    out["text"] = json!(text);
    out["content"] = json!(text);
    if r["persisted_turn"].is_object() {
        out["persisted_turn"] = r["persisted_turn"].clone();
        out["persisted_turn"]["submission_id"] = json!(captured["submission_ids"][0]
            .as_str()
            .unwrap_or(&row.request_id));
    }
    if let Some(notice) = owner_stop_notice(row, captured, outcome) {
        if out["warning"].is_null() {
            out["warning"] = json!(notice);
        }
    }
    out
}
pub fn full_disk_notice(captured: &Value) -> &'static str {
    if !captured["result"]["persisted_turn"]["final_assistant_row_id"].is_null() {
        "The disk is full. The reply is in session history. Amateras will record the remaining status when space is available."
    } else {
        "The disk is full. This reply was not saved to session history. Free disk space before sending another message."
    }
}
fn generation(row: &AdmissionRecord, epoch: i64) -> ResultRow<i64> {
    if epoch <= 0 || row.owner_epoch != Some(epoch) || row.status != AdmissionStatus::Started {
        return Err(AuthorityRefusal::new("stale_epoch").into());
    }
    row.generation
        .filter(|n| *n > 0)
        .ok_or_else(|| AuthorityRefusal::new("stale_generation").into())
}
fn backoff(wait: Duration) -> Duration {
    wait.saturating_mul(2).min(Duration::from_secs(30))
}
pub fn recover_failed_settlement(
    repo: &impl AdmissionRepository,
    row: &AdmissionRecord,
    epoch: i64,
    mut transfers: impl FnMut() -> Option<SteerTransfers>,
    mut wait: impl FnMut(Duration) -> bool,
) -> ResultRow<Transition> {
    let generation = generation(row, epoch)?;
    let mut disk = Duration::from_secs(2);
    loop {
        match repo.mark_unknown(epoch, &row.admission_id, generation, transfers()) {
            Ok(v) => return Ok(v),
            Err(e) if e.store_failure().is_some() => {
                let delay = if matches!(&e, PersistenceError::DiskFull(_)) {
                    let d = disk;
                    disk = backoff(d);
                    d
                } else {
                    Duration::from_secs(1)
                };
                if !wait(delay) {
                    return Err(e);
                }
            }
            Err(e) => return Err(e),
        }
    }
}
/// Callers retain this state until publication and delivery complete. Re-entry
/// cannot submit a second settlement or replay a frame after a successful publish.
#[derive(Default)]
pub struct RecoveryState {
    binding: Option<(String, String, i64, i64)>,
    committed: Option<AdmissionRecord>,
    shown: bool,
}
impl RecoveryState {
    pub fn committed(&self) -> Option<&AdmissionRecord> {
        self.committed.as_ref()
    }
    pub fn shown(&self) -> bool {
        self.shown
    }
}
pub struct Turn<'a> {
    pub row: &'a AdmissionRecord,
    pub epoch: i64,
    pub response: Option<&'a str>,
    pub captured: &'a Value,
    pub outcome: &'a str,
    pub execution: &'a Value,
}
fn publish(
    stream: &mut SessionEvents,
    turn: &Turn<'_>,
    outcome: &str,
    unsaved: bool,
) -> ResultRow<Value> {
    let mut payload = completion_payload(turn.row, outcome, turn.response, turn.captured);
    if unsaved {
        payload["warning"] = json!(full_disk_notice(turn.captured));
        payload["failure_reason"] = json!("disk_full");
    }
    stream
        .publish(
            &turn.row.target_session_id,
            &payload,
            "complete",
            turn.execution,
        )
        .map_err(|_| AuthorityRefusal::new("publication_failed").into())
}
/// The host supplies a fresh copy of its already prepared settlement plus current
/// steer transfers. wait must yield outside the authority lock and stop on retirement.
pub fn settle_with_retry(
    repo: &impl AdmissionRepository,
    state: &mut RecoveryState,
    turn: &Turn<'_>,
    stream: &mut SessionEvents,
    mut decision: impl FnMut() -> Settle,
    mut wait: impl FnMut(Duration) -> bool,
    mut fanout: impl FnMut(Value),
) -> ResultRow<AdmissionRecord> {
    let row = turn.row;
    let generation = generation(row, turn.epoch)?;
    let key = (
        row.target_session_id.clone(),
        row.admission_id.clone(),
        turn.epoch,
        generation,
    );
    if state.binding.as_ref().is_some_and(|k| k != &key) {
        return Err(AuthorityRefusal::new("admission_conflict").into());
    }
    state.binding = Some(key);
    let mut delays = [Duration::from_millis(500), Duration::from_secs(2)].into_iter();
    let mut disk = Duration::from_secs(2);
    loop {
        if let Some(settled) = state.committed.as_ref() {
            if !state.shown {
                let frame = publish(
                    stream,
                    turn,
                    settled.outcome.as_deref().unwrap_or(turn.outcome),
                    false,
                )?;
                state.shown = true;
                fanout(frame);
            }
            return Ok(settled.clone());
        }
        match repo.settle(turn.epoch, &row.admission_id, generation, decision()) {
            Ok(result) => {
                state.committed = Some(result);
            }
            Err(e) if e.store_failure().is_some() => {
                let delay = if let Some(delay) = delays.next() {
                    delay
                } else if matches!(&e, PersistenceError::DiskFull(_)) {
                    if !state.shown {
                        let frame = publish(stream, turn, turn.outcome, true)?;
                        state.shown = true;
                        fanout(frame);
                    }
                    let delay = disk;
                    disk = backoff(disk);
                    delay
                } else {
                    return Err(e);
                };
                if !wait(delay) {
                    return Err(e);
                }
            }
            Err(e) => return Err(e),
        }
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Row {
        submission_ids,
    }
}

pub const FULL_DISK_RETRY_S: f64 = 2.0;
pub const FULL_DISK_RETRY_MAX_S: f64 = 30.0;

crate::native::inputs::fields! {
    @module runtime_inputs;
    CapturedResult {
        error_surface,
        failure_reason,
        final_response,
        last_reasoning,
        local_viewer,
        model || "",
        notification_reply_muted ["_notification_reply_muted"],
        persisted_turn,
        provider || "",
        response_previewed,
        response_reused,
        response_transformed,
        runtime_footer,
        silenced,
        stored_notice,
        unsaved,
        warning,
    }
    Value {
        error,
        error_surface,
    }
}

crate::native::inputs::required! {
    Captured {
        result,
        session_usage,
    }
    CapturedResult {
        failure_reason,
        last_reasoning,
        persisted_turn,
        unsaved,
        warning,
    }
    Complete {
        status,
        text,
    }
    Current {
        status,
    }
    Member {
        admission_id,
    }
    Row {
        admission_id,
        generation,
        target_session_id,
    }
    Settled {
        outcome,
    }
    Settlement {
        prepared,
        response,
        settled,
    }
    Stored {
        result,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Settlement {
        settled ["settled"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Complete {
        text,
        warning,
    }
    Persisted {
        final_assistant_row_id,
    }
    Settlement {
        prepared,
        shown,
    }
}

crate::native::inputs::assign! {
    Complete {
        set_error_surface ["error_surface"],
        set_failure_reason ["failure_reason"],
        set_persisted_turn ["persisted_turn"],
        set_reasoning ["reasoning"],
        set_response_previewed ["response_previewed"] => true,
        set_response_reused ["response_reused"] => true,
        set_response_transformed ["response_transformed"] => true,
        set_runtime_footer ["runtime_footer"],
        set_text ["text"],
        set_unsaved ["unsaved"],
        set_usage ["usage"],
        set_warning ["warning"],
    }
    Kept {
        set_shown ["shown"] => true,
    }
    Settlement {
        set_prepared ["prepared"],
        set_shown ["shown"] => true,
    }
}

crate::native::inputs::checks! {
    CapturedResult {
        has_local_viewer ["local_viewer"] truthy,
        has_response_previewed ["response_previewed"] truthy,
        has_response_reused ["response_reused"] truthy,
        has_response_transformed ["response_transformed"] truthy,
        silenced_is_true ["silenced"] eq => true,
    }
    Complete {
        has_text ["text"] truthy,
    }
    Persisted {
        final_assistant_row_id_is_not_null ["final_assistant_row_id"] ne => null,
    }
    Settlement {
        has_shown ["shown"] truthy,
    }
}
