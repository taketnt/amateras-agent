use crate::persistence::sqlite::authority::_local;
use rusqlite::{Connection, OptionalExtension};

#[derive(Clone, Default)]
pub struct View {
    pub subscribers: usize,
    pub detached: bool,
    pub history_mount: bool,
}

pub fn closed_idle_unviewed(
    live: Option<&View>,
    execution_state: &str,
    target_ended_at: Option<f64>,
) -> bool {
    live.is_some_and(|v| {
        v.subscribers == 0
            && execution_state == "idle"
            && (v.detached || v.history_mount || target_ended_at.is_some())
    })
}

pub fn target_ended_at(db: &Connection, sid: &str) -> rusqlite::Result<Option<f64>> {
    let Ok(receipt) = _local::receipt(db, sid) else {
        return Ok(None);
    };
    db.query_row(
        "SELECT ended_at FROM sessions WHERE id=?",
        [receipt.current_target().0],
        |row| row.get::<_, Option<f64>>(0),
    )
    .optional()
    .map(Option::flatten)
}

pub fn closed_and_unviewed(
    db: &Connection,
    sid: &str,
    live: Option<&View>,
    state: &str,
) -> rusqlite::Result<bool> {
    let Some(v) = live else { return Ok(false) };
    if v.subscribers != 0 || state != "idle" {
        return Ok(false);
    }
    if v.detached || v.history_mount {
        return Ok(true);
    }
    Ok(closed_idle_unviewed(live, state, target_ended_at(db, sid)?))
}
