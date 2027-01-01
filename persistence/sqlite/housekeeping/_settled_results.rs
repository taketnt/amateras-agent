//! Compact terminal results only after the retry window. The cursor and
//! rewritten receipts commit together in the caller's write transaction.
use super::state_meta::{get, set};
use crate::persistence::{
    authority::vocabulary::{RETRY_HORIZON_S, STEERING},
    sqlite::conversation::_store::retirement::compact_result,
};
use rusqlite::{params, Connection, OptionalExtension, Result, Transaction};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, HashSet},
    time::{SystemTime, UNIX_EPOCH},
};

pub const STATE_KEY: &str = "gateway.admission.result_compaction.v1";
pub const MARK_INTERVAL_S: f64 = 3600.;
pub const MAX_ROWS: usize = 64;
pub const MAX_CHARS: usize = 16 * 1024 * 1024;

#[derive(Default, PartialEq, Clone)]
struct State {
    marks: Vec<(f64, i64)>,
    seq: i64,
    waiting: BTreeMap<i64, Option<f64>>,
}
impl State {
    fn parse(raw: &str) -> Option<Self> {
        let doc: Value = serde_json::from_str(raw).ok()?;
        let seq = doc["seq"].as_i64()?;
        let mut state = Self {
            seq,
            ..Self::default()
        };
        for mark in doc["marks"].as_array()? {
            let [at, top] = mark.as_array()?.as_slice() else {
                return None;
            };
            state.marks.push((at.as_f64()?, top.as_i64()?));
        }
        for (k, v) in doc["waiting"].as_object()? {
            if !k.bytes().all(|c| c.is_ascii_digit()) {
                return None;
            }
            state.waiting.insert(
                k.parse().ok()?,
                if v.is_null() { None } else { Some(v.as_f64()?) },
            );
        }
        Some(state)
    }
    fn load(db: &Connection) -> Result<Self> {
        Ok(get(db, STATE_KEY)?
            .as_deref()
            .and_then(Self::parse)
            .unwrap_or_default())
    }
    fn mark_due(&self, now: f64) -> bool {
        self.marks
            .last()
            .is_none_or(|m| now - m.0 >= MARK_INTERVAL_S)
    }
    fn aged(&self, threshold: f64) -> Option<usize> {
        self.marks.iter().rposition(|m| m.0 <= threshold)
    }
    fn ready(&self, threshold: f64) -> Vec<i64> {
        self.waiting
            .range(..=self.seq)
            .filter_map(|(&seq, at)| at.is_some_and(|t| t <= threshold).then_some(seq))
            .collect()
    }
    fn record_mark(&mut self, db: &Connection, now: f64) -> Result<()> {
        let mut query=db.prepare("SELECT seq FROM session_admissions WHERE status!='terminal' OR (status='terminal' AND outcome=?1)")?;
        let unsettled = query
            .query_map([STEERING], |row| row.get(0))?
            .collect::<Result<HashSet<i64>>>()?;
        let mut exists =
            db.prepare("SELECT EXISTS(SELECT 1 FROM session_admissions WHERE seq=?1)")?;
        let mut deleted = Vec::new();
        for (&seq, at) in &mut self.waiting {
            if unsettled.contains(&seq) {
                *at = None
            } else if at.is_none() {
                if exists.query_row([seq], |r| r.get::<_, bool>(0))? {
                    *at = Some(now)
                } else {
                    deleted.push(seq)
                }
            }
        }
        for id in deleted {
            self.waiting.remove(&id);
        }
        for id in unsettled {
            self.waiting.insert(id, None);
        }
        self.marks.push((
            now,
            db.query_row(
                "SELECT COALESCE(MAX(seq),0) FROM session_admissions",
                [],
                |r| r.get(0),
            )?,
        ));
        Ok(())
    }
}

fn clock() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64()
}
pub fn settled_results_due(db: &Connection) -> Result<bool> {
    due_at(db, clock(), RETRY_HORIZON_S as f64)
}
pub fn due_at(db: &Connection, now: f64, older_than: f64) -> Result<bool> {
    let s = State::load(db)?;
    let threshold = now - older_than;
    Ok(s.mark_due(now)
        || s.aged(threshold).is_some_and(|i| s.seq < s.marks[i].1)
        || !s.ready(threshold).is_empty())
}
pub fn compact_settled_results(tx: &Transaction<'_>) -> Result<usize> {
    compact_at(tx, clock(), RETRY_HORIZON_S as f64, MAX_ROWS, MAX_CHARS)
}
#[derive(Default)]
struct Budget {
    visited: usize,
    compacted: usize,
    spent: usize,
}
impl Budget {
    fn full(&self, rows: usize, chars: usize) -> bool {
        self.visited >= rows || (self.compacted > 0 && self.spent >= chars)
    }
    fn visit(&mut self, db: &Connection, id: &str) -> Result<()> {
        let size = compact_result(db, id)?;
        if size > 0 {
            self.compacted += 1;
            self.spent = self.spent.saturating_add(size)
        }
        Ok(())
    }
}
pub fn compact_at(
    tx: &Transaction<'_>,
    now: f64,
    older_than: f64,
    max_rows: usize,
    max_chars: usize,
) -> Result<usize> {
    if !now.is_finite() || !older_than.is_finite() || older_than < 0.0 {
        return Err(rusqlite::Error::InvalidParameterName("retry window".into()));
    }
    let mut state = State::load(tx)?;
    let before = state.clone();
    if state.mark_due(now) {
        state.record_mark(tx, now)?
    }
    let threshold = now - older_than;
    let mut budget = Budget::default();
    if let Some(i) = state.aged(threshold) {
        let top = state.marks[i].1;
        state.marks.drain(..i);
        let mut query=tx.prepare("SELECT seq,admission_id FROM session_admissions WHERE seq>?1 AND seq<=?2 AND status='terminal' AND outcome IS NOT ?3 ORDER BY seq LIMIT ?4")?;
        let mut rows = query.query(params![state.seq, top, STEERING, max_rows])?;
        let mut scanned = 0;
        let mut stopped = false;
        while let Some(row) = rows.next()? {
            if budget.full(max_rows, max_chars) {
                stopped = true;
                break;
            }
            let seq: i64 = row.get(0)?;
            state.seq = seq;
            scanned += 1;
            if !state.waiting.contains_key(&seq) {
                budget.visited += 1;
                budget.visit(tx, &row.get::<_, String>(1)?)?;
            }
        }
        // Advance past gaps only if we consumed the entire short page.
        if scanned < max_rows && !stopped {
            state.seq = top
        }
    }
    for seq in state.ready(threshold) {
        if budget.full(max_rows, max_chars) {
            break;
        }
        budget.visited += 1;
        let row=tx.query_row("SELECT admission_id,status='terminal' AND outcome IS NOT ?1 FROM session_admissions WHERE seq=?2",params![STEERING,seq],|r|Ok((r.get::<_,String>(0)?,r.get::<_,bool>(1)?))).optional()?;
        if matches!(row, Some((_, false))) {
            state.waiting.insert(seq, None);
            continue;
        }
        state.waiting.remove(&seq);
        if let Some((id, _)) = row {
            budget.visit(tx, &id)?
        }
    }
    if before != state {
        let doc = json!({"marks":state.marks,"seq":state.seq,"waiting":state.waiting});
        set(tx, STATE_KEY, &doc.to_string())?;
    }
    Ok(budget.compacted)
}

crate::native::inputs::required! {
    State {
        marks,
        seq,
        waiting,
    }
}

crate::native::inputs::assign! {
    State {
        set_marks ["marks"],
        set_seq ["seq"],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::persistence::sqlite::conversation::_store::terminal::{
        encode_result, RESULT_PREFIX,
    };

    fn database() -> Connection {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE session_admissions(seq INTEGER PRIMARY KEY,admission_id TEXT,status TEXT,outcome TEXT);
 CREATE TABLE state_meta(key TEXT PRIMARY KEY,value TEXT NOT NULL);
 INSERT INTO session_admissions VALUES (1,'a','terminal','completed'),(2,'b','started',NULL),(3,'c','terminal','steering'),(4,'d','terminal',NULL);").unwrap();
        for id in ["a", "b", "c", "d"] {
            let doc = json!({"result":{"final_response":id,"messages":[{"role":"assistant","content":id}],"last_reasoning":"secret","_turn_user_row":1,"tools":[1],"extra":42}});
            set(
                &db,
                &format!("{RESULT_PREFIX}{id}"),
                &encode_result(doc).to_string(),
            )
            .unwrap();
        }
        db
    }
    fn result(db: &Connection, id: &str) -> Value {
        serde_json::from_str(&get(db, &format!("{RESULT_PREFIX}{id}")).unwrap().unwrap()).unwrap()
    }
    #[test]
    fn settlement_restarts_the_retention_clock() {
        let mut db = database();
        let tx = db.transaction().unwrap();
        assert!(due_at(&tx, 0., 7200.).unwrap());
        assert_eq!(compact_at(&tx, 0., 7200., 64, 10000).unwrap(), 0);
        assert!(!due_at(&tx, 3599., 7200.).unwrap());
        tx.execute(
            "UPDATE session_admissions SET status='terminal',outcome='steered' WHERE seq=2",
            [],
        )
        .unwrap();
        assert_eq!(compact_at(&tx, 3600., 7200., 64, 10000).unwrap(), 0);
        assert_eq!(compact_at(&tx, 7200., 7200., 64, 10000).unwrap(), 2);
        assert_eq!(
            result(&tx, "a"),
            json!({"result":{"final_response":"a","messages":[],"extra":42}})
        );
        assert!(result(&tx, "b").get("_stored").is_some());
        assert!(result(&tx, "c").get("_stored").is_some());
        assert_eq!(compact_at(&tx, 10800., 7200., 64, 10000).unwrap(), 1);
        assert_eq!(result(&tx, "b")["result"]["messages"], json!([]));
        assert!(result(&tx, "c").get("_stored").is_some());
        tx.commit().unwrap();
        assert!(!due_at(&db, 10801., 7200.).unwrap());
    }
    #[test]
    fn budget_resumes_and_rollback_restores_both_state_and_receipts() {
        let mut db = database();
        let tx = db.transaction().unwrap();
        assert_eq!(compact_at(&tx, 0., 0., 64, 1).unwrap(), 1);
        assert_eq!(State::load(&tx).unwrap().seq, 1);
        assert!(due_at(&tx, 1., 0.).unwrap());
        assert_eq!(compact_at(&tx, 1., 0., 1, 1).unwrap(), 1);
        assert_eq!(State::load(&tx).unwrap().seq, 4);
        tx.rollback().unwrap();
        assert!(get(&db, STATE_KEY).unwrap().is_none());
        assert!(result(&db, "a").get("_stored").is_some());
    }
    #[test]
    fn malformed_state_and_damaged_result_do_not_block_later_rows() {
        let mut db = database();
        let tx = db.transaction().unwrap();
        set(&tx, STATE_KEY, r#"{"seq":false,"marks":[],"waiting":{}}"#).unwrap();
        set(&tx, &format!("{RESULT_PREFIX}a"), "{").unwrap();
        assert_eq!(compact_at(&tx, 10., 0., 64, 10000).unwrap(), 1);
        assert_eq!(
            get(&tx, &format!("{RESULT_PREFIX}a")).unwrap().as_deref(),
            Some("{")
        );
        assert_eq!(State::load(&tx).unwrap().seq, 4);
        tx.execute("DELETE FROM session_admissions WHERE seq=2", [])
            .unwrap();
        assert_eq!(compact_at(&tx, 3610., 0., 64, 10000).unwrap(), 0);
        assert!(!State::load(&tx).unwrap().waiting.contains_key(&2));
    }
}
