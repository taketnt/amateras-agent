//! Live listing with admission snapshots and pre/post visibility masks.
use super::session_local_close::{closed_idle_unviewed, target_ended_at, View};
use crate::persistence::{
    conversation::sessions::{LiveListingRow, PendingAdmissionRef},
    core::identity::SessionId,
};
use rusqlite::{Connection, OptionalExtension, Result};
use std::collections::{HashMap, HashSet};

pub const LISTING_BATCH: usize = 256;
#[derive(Clone, Default)]
pub struct Live {
    pub view: View,
    pub generation: u64,
    pub shown: HashSet<String>,
    pub settling: Vec<PendingAdmissionRef>,
    pub waiting_controls: bool,
    pub open_requests: bool,
}
pub struct LiveEntry {
    pub live: Live,
    pub row: LiveListingRow,
    pub pending: Vec<PendingAdmissionRef>,
    pub closed: bool,
}
impl LiveEntry {
    pub fn active(&self) -> super::session_active_list::LiveEntry<'_> {
        super::session_active_list::LiveEntry {
            row: &self.row,
            pending: &self.pending,
            running: execution_state(&self.pending) == "running",
            closed: self.closed,
            waiting_controls: self.live.waiting_controls,
            open_requests: self.live.open_requests,
            mount_generation: self.live.generation,
        }
    }
}
pub fn shown_before_read(live: Option<&Live>) -> HashSet<String> {
    live.map(|v| v.shown.clone()).unwrap_or_default()
}
pub fn masked_pending(
    live: &Live,
    rows: Vec<PendingAdmissionRef>,
    before: &HashSet<String>,
) -> Vec<PendingAdmissionRef> {
    let mut merged = HashMap::new();
    for row in rows.into_iter().chain(live.settling.iter().cloned()) {
        if !before.contains(&row.admission_id) && !live.shown.contains(&row.admission_id) {
            merged.insert(row.admission_id.clone(), row);
        }
    }
    let mut out: Vec<_> = merged.into_values().collect();
    out.sort_by_key(|row| row.seq);
    out
}
pub fn execution_state(rows: &[PendingAdmissionRef]) -> &'static str {
    if rows.iter().any(|r| r.status == "unknown") {
        "unknown"
    } else if rows.iter().any(|r| r.status == "started") {
        "running"
    } else {
        "idle"
    }
}
pub fn running_turn_started_at(rows: &[PendingAdmissionRef]) -> Option<f64> {
    if execution_state(rows) != "running" {
        return None;
    }
    rows.iter()
        .filter(|r| r.status == "started")
        .filter_map(|r| r.started_at)
        .reduce(f64::min)
}

/// The host returns only readable, still-mounted sessions on both lookups.
pub fn live_entries(
    db: &Connection,
    ids: &[String],
    mut authorized: impl FnMut(&str) -> Option<Live>,
    retiring: impl Fn() -> bool,
) -> Result<Vec<LiveEntry>> {
    let mut out = Vec::new();
    for chunk in ids.chunks(LISTING_BATCH) {
        if retiring() {
            return Ok(vec![]);
        }
        let batch: Vec<_> = chunk
            .iter()
            .filter_map(|id| authorized(id).map(|live| (id, live)))
            .collect();
        let tx = db.unchecked_transaction()?;
        let mut facts = Vec::new();
        {
            let mut sessions = tx.prepare(
                "SELECT source,title,started_at,ended_at,row_count,model,hidden,archived,
                runtime_revision,runtime_generation FROM sessions WHERE id=?",
            )?;
            let mut pending=tx.prepare("SELECT admission_id,seq,status,started_at FROM session_admissions
                WHERE target_session_id=? AND status IN ('started','queued','unknown') ORDER BY seq")?;
            for (sid, old) in batch {
                let Some(mut row) = sessions
                    .query_row([sid], |r| {
                        Ok(LiveListingRow {
                            id: SessionId(sid.clone()),
                            source: r.get::<_, Option<String>>(0)?.unwrap_or_default(),
                            title: r.get(1)?,
                            started_at: r.get::<_, Option<f64>>(2)?.unwrap_or_default(),
                            ended_at: r.get(3)?,
                            message_count: r.get(4)?,
                            model: r.get(5)?,
                            hidden: r.get(6)?,
                            archived: r.get(7)?,
                            runtime_revision: r.get(8)?,
                            runtime_generation: r.get(9)?,
                            target_ended_at: None,
                        })
                    })
                    .optional()?
                else {
                    continue;
                };
                row.target_ended_at = target_ended_at(&tx, sid)?;
                let refs = pending
                    .query_map([sid], |r| {
                        Ok(PendingAdmissionRef {
                            admission_id: r.get(0)?,
                            seq: r.get(1)?,
                            status: r.get(2)?,
                            started_at: r.get(3)?,
                        })
                    })?
                    .collect::<Result<Vec<_>>>()?;
                facts.push((row, refs, old));
            }
        }
        tx.commit()?;
        if retiring() {
            return Ok(vec![]);
        }
        for (row, refs, old) in facts {
            let Some(live) = authorized(&row.id.0) else {
                continue;
            };
            if live.generation != old.generation {
                continue;
            }
            let pending = masked_pending(&live, refs, &old.shown);
            let closed = closed_idle_unviewed(
                Some(&live.view),
                execution_state(&pending),
                row.target_ended_at,
            );
            out.push(LiveEntry {
                live,
                row,
                pending,
                closed,
            });
        }
    }
    if retiring() {
        out.clear();
    }
    Ok(out)
}

pub fn matches_skipped_reasons(value: &str) -> bool {
    matches!(
        value,
        "permission_denied" | "profile_mismatch" | "not_found"
    )
}

crate::native::inputs::required! {
    Row {
        admission_id,
        runtime_generation,
        runtime_revision,
        seq,
        started_at,
        status,
        target_ended_at,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Statuses {
        started ["started"],
        unknown ["unknown"],
    }
}
