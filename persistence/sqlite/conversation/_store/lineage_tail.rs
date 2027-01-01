//! Snapshot-consistent pages over compression segments, ordered oldest first.
use super::{
    compaction_display::later_copy_ids,
    display_reconcile::fold,
    sql_common::in_one_read,
    uid_projection::{active, flag, id, stored_rows, uid, UidGroups},
};
use crate::persistence::conversation::messages::TranscriptCursor;
use rusqlite::{Connection, Result};
use serde_json::Value;
use std::collections::HashMap;

#[derive(Default)]
pub struct LineageRows {
    pub rows: Vec<Value>,
    pub first_ids: HashMap<i64, i64>,
    pub sort_positions: HashMap<i64, i64>,
}

pub fn slice_lineage_rows(
    set: &LineageRows,
    limit: Option<usize>,
    offset: usize,
    latest: bool,
    before: Option<(i64, i64)>,
) -> (&[Value], bool) {
    let rows = &set.rows;
    let n = limit.unwrap_or(usize::MAX);
    if limit == Some(0) {
        return (&[], false);
    }
    if latest || before.is_some() {
        let end = if let Some((pos, durable)) = before {
            rows.iter()
                .position(|r| {
                    id(r).is_some_and(|k| k == durable || set.first_ids.get(&k) == Some(&durable))
                })
                .or_else(|| {
                    rows.iter().position(|r| {
                        id(r).is_some_and(|k| {
                            set.sort_positions.get(&k).copied().unwrap_or(k) >= pos
                        })
                    })
                })
                .unwrap_or(rows.len())
        } else {
            rows.len().saturating_sub(offset)
        };
        let start = end.saturating_sub(n);
        (&rows[start..end], start > 0)
    } else {
        let start = offset.min(rows.len());
        let end = start.saturating_add(n).min(rows.len());
        (&rows[start..end], end < rows.len())
    }
}

/// An occurrence may be carried into later segments. Pair the nth occurrence only
/// with the nth one in each segment so repeated live messages remain independent.
pub fn lineage_rows(db: &Connection, segments: &[String], display: bool) -> Result<LineageRows> {
    let mut raw = Vec::new();
    for sid in segments {
        let mut part = stored_rows(db, sid)?;
        if display {
            fold(&mut part);
        }
        raw.extend(part);
    }
    let skip = later_copy_ids(&raw, display);
    raw.retain(|r| !id(r).is_some_and(|k| skip.contains(&k)));
    let groups = UidGroups::new(&raw);
    let mut shown = if display {
        groups.project(&raw)
    } else {
        raw.iter().filter(|r| active(r)).cloned().collect()
    };
    if display {
        shown.retain(|r| {
            !flag(&r["display_metadata"]["model_only"])
                && r["display_kind"] != "hidden"
                && r["display_metadata"]["compaction_inflight_task_restatement"] != true
                && !r["content"]
                    .as_str()
                    .is_some_and(|s| s.starts_with("[STILL IN PROGRESS"))
        });
    }
    let mut set = LineageRows::default();
    let mut counts = HashMap::new();
    let mut slots: HashMap<(String, usize), usize> = HashMap::new();
    let mut positions = Vec::new();
    for mut r in shown {
        let Some(k) = id(&r) else {
            continue;
        };
        let sid = r["session_id"].as_str().unwrap_or("").to_owned();
        let mut first = if display {
            r["display_order"].as_i64().unwrap_or(k)
        } else {
            k
        };
        let mut slot = None;
        if let Some(u) = uid(&r) {
            if display {
                if let Some(g) = groups
                    .groups
                    .get(&(sid.clone(), u.to_owned()))
                    .filter(|g| g.live_ids.len() <= 1)
                {
                    first = first.min(g.first_id);
                }
            }
            let n = counts.entry((sid, u.to_owned())).or_insert(0usize);
            slot = Some(*slots.entry((u.to_owned(), *n)).or_insert(set.rows.len()));
            *n += 1;
        }
        let index = slot.unwrap_or(set.rows.len());
        if index < set.rows.len() {
            let prior = &set.rows[index];
            if display && flag(&r["_compressed_summary"]) && !flag(&prior["_compressed_summary"]) {
                continue;
            }
            if let Some(t) = prior["timestamp"].as_f64() {
                if r["timestamp"].as_f64().is_none_or(|x| x > t) {
                    r["timestamp"] = t.into();
                }
            }
            set.rows[index] = r;
        } else {
            positions.push(first);
            set.rows.push(r);
        }
    }
    for (row, pos) in set.rows.iter().zip(positions) {
        if let Some(k) = id(row) {
            set.first_ids.insert(k, pos);
            set.sort_positions.insert(k, pos);
        }
    }
    set.rows
        .sort_by_key(|r| id(r).and_then(|k| set.sort_positions.get(&k).copied()));
    Ok(set)
}

pub fn read_lineage_tail_page(
    db: &Connection,
    segments: &[String],
    display: bool,
    limit: usize,
    offset: usize,
    before: Option<&TranscriptCursor>,
) -> Result<(LineageRows, bool)> {
    in_one_read(db, |db| {
        let mut all = lineage_rows(db, segments, display)?;
        let (page, more) = slice_lineage_rows(
            &all,
            Some(limit),
            offset,
            true,
            before.map(|c| (c.position, c.durable_id.0)),
        );
        all.rows = page.to_vec();
        Ok((all, more))
    })
}

crate::native::inputs::required! {
    Row {
        absorbed_message_uids,
        display_order,
        id,
        message_uid,
        timestamp,
    }
}
