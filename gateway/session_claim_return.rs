//! Return a drain claim only while the live turn and the SQLite generation agree.
use crate::persistence::authority::admissions::{
    AdmissionRepository, AdmissionStatus, ClaimedAdmission, ResultRow, ReturnedBatch,
};
use std::collections::BTreeSet;

#[derive(Default)]
pub struct LiveClaim {
    pub session_id: String,
    pub executing: Option<i64>,
    pub pending_stop: Option<i64>,
    pub delivered_stop: Option<i64>,
    pub pending_steer: Option<i64>,
    pub steer_transfer: Option<i64>,
    pub returned_generation: Option<i64>,
    pub paused_for_drain: bool,
}
pub struct InputContext<'a> {
    pub viewer_input: bool,
    pub api_server: bool,
    pub has_turn_author: bool,
    pub is_command: bool,
    pub waiters: &'a BTreeSet<String>,
}
fn only_the_row(claim: &ClaimedAdmission, input: &InputContext<'_>) -> bool {
    input.viewer_input
        && !input.api_server
        && !input.has_turn_author
        && !input.is_command
        && std::iter::once(claim).chain(&claim.batch).all(|member| {
            let row = &member.record;
            !input.waiters.contains(&row.admission_id)
                && row.payload.get("finite").and_then(|v| v.as_bool()) != Some(true)
                && row
                    .payload
                    .get("text")
                    .and_then(|v| v.as_str())
                    .is_some_and(|t| !t.trim_start().starts_with('/'))
        })
}
/// Hold the same live-state lock as stop and steer throughout this synchronous operation.
fn start_return(
    repo: &impl AdmissionRepository,
    live: &mut LiveClaim,
    claim: &ClaimedAdmission,
    epoch: i64,
    generation: i64,
    stamped: bool,
) -> ResultRow<bool> {
    if generation <= 0
        || epoch <= 0
        || live.session_id != claim.record.target_session_id
        || live.returned_generation.is_some()
        || stamped && live.executing != Some(generation)
        || [
            live.pending_stop,
            live.delivered_stop,
            live.pending_steer,
            live.steer_transfer,
        ]
        .contains(&Some(generation))
    {
        return Ok(false);
    }
    let mut batch = ReturnedBatch::new();
    for member in std::iter::once(claim).chain(&claim.batch) {
        let row = &member.record;
        if row.owner_epoch != Some(epoch)
            || row.generation != Some(generation)
            || row.status != AdmissionStatus::Started
            || row.target_session_id != live.session_id
            || batch
                .insert(row.admission_id.clone(), member.queued_owner_epoch)
                .is_some()
        {
            return Ok(false);
        }
    }
    batch.remove(&claim.record.admission_id);
    let restored = repo.return_claim(
        epoch,
        &claim.record.admission_id,
        generation,
        claim.queued_owner_epoch,
        (!batch.is_empty()).then_some(&batch),
    )?;
    if restored.status != AdmissionStatus::Queued || restored.generation.is_some() {
        return Ok(false);
    }
    live.returned_generation = Some(generation);
    Ok(true)
}
pub fn give_back_claim(
    repo: &impl AdmissionRepository,
    live: &mut LiveClaim,
    claim: &ClaimedAdmission,
    epoch: i64,
    generation: i64,
    input: &InputContext<'_>,
) -> ResultRow<bool> {
    if !only_the_row(claim, input) {
        return Ok(false);
    }
    start_return(repo, live, claim, epoch, generation, true)
}
pub fn return_unstamped(
    repo: &impl AdmissionRepository,
    live: &mut LiveClaim,
    claim: &ClaimedAdmission,
    epoch: i64,
) -> ResultRow<bool> {
    let Some(generation) = claim.record.generation else {
        return Ok(false);
    };
    start_return(repo, live, claim, epoch, generation, false)
}
pub fn release_returned(live: &mut LiveClaim, generation: i64) -> bool {
    if live.returned_generation != Some(generation)
        || live.executing.is_some_and(|g| g != generation)
    {
        return false;
    }
    live.executing = None;
    live.paused_for_drain = true;
    true
}
/// The authority cancels only queued rows and returns the new generation if a claimant won the race.
pub fn stop_returned(
    live: &LiveClaim,
    claim: &ClaimedAdmission,
    mut cancel_or_claimed: impl FnMut(&str, &str) -> ResultRow<Option<i64>>,
) -> ResultRow<Option<i64>> {
    if live.returned_generation.is_none()
        || claim.record.generation != live.returned_generation
        || claim.record.target_session_id != live.session_id
    {
        return Ok(None);
    }
    for row in std::iter::once(claim).chain(&claim.batch) {
        if row.record.target_session_id != live.session_id
            || row.record.generation != live.returned_generation
        {
            return Ok(None);
        }
        if let Some(generation) = cancel_or_claimed(&live.session_id, &row.record.admission_id)? {
            return Ok(Some(generation));
        }
    }
    Ok(None)
}

crate::native::failure::named! {
    ClaimReturned: ["Exception"],
}

crate::native::inputs::required! {
    Row {
        admission_id,
        generation,
        payload,
    }
    Started {
        generation,
    }
}
