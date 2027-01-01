//! Scheduled parks, typed marker parsing and transactional deadline recovery.
use super::kanban_db_connect::check_write;
use crate::cron::jobs_time::{now_epoch, oneshot_instant};
use rusqlite::{params, Connection, Transaction, TransactionBehavior};
use serde_json::{json, Value};
pub const SCHEDULED_WAKE_REASON: &str = "scheduled deadline elapsed";

pub fn parse_until_iso(text: &str) -> Option<i64> {
    parse_until_in(text, None)
}
pub fn parse_until_in(text: &str, zone: Option<&str>) -> Option<i64> {
    oneshot_instant(text, zone)
        .filter(|v| v.is_finite())
        .map(|v| v as i64)
}
fn marker_token(s: &str) -> &str {
    s.trim()
        .split(|c: char| c.is_whitespace() || matches!(c, ',' | ';'))
        .next()
        .unwrap_or_default()
        .trim_matches(|c: char| "\x60'\"()[]<>".contains(c))
}
fn digits(s: &[u8], pos: usize, n: usize) -> bool {
    s.get(pos..pos + n)
        .is_some_and(|v| v.iter().all(u8::is_ascii_digit))
}
fn instant_end(value: &str) -> Option<usize> {
    let s = value.as_bytes();
    if !digits(s, 0, 4)
        || s.get(4) != Some(&b'-')
        || !digits(s, 5, 2)
        || s.get(7) != Some(&b'-')
        || !digits(s, 8, 2)
    {
        return None;
    }
    if !matches!(s.get(10), Some(b'T' | b' '))
        || !digits(s, 11, 2)
        || s.get(13) != Some(&b':')
        || !digits(s, 14, 2)
    {
        return Some(10);
    }
    let mut i = 16;
    if s.get(i) == Some(&b':') && digits(s, i + 1, 2) {
        i += 3;
    }
    if matches!(s.get(i), Some(b'.' | b',')) && digits(s, i + 1, 1) {
        i += 1;
        for _ in 0..6 {
            if !digits(s, i, 1) {
                break;
            }
            i += 1;
        }
    }
    match s.get(i) {
        Some(b'Z' | b'z') => i += 1,
        Some(b'+' | b'-') if digits(s, i + 1, 2) => {
            let min = i + 3 + usize::from(s.get(i + 3) == Some(&b':'));
            if digits(s, min, 2) {
                i = min + 2;
            }
        }
        _ => {}
    }
    Some(i)
}
pub fn parse_scheduled_marker(text: Option<&str>) -> (Option<&str>, Option<i64>) {
    parse_scheduled_in(text, None)
}
pub fn parse_scheduled_in<'a>(
    text: Option<&'a str>,
    zone: Option<&str>,
) -> (Option<&'a str>, Option<i64>) {
    let Some((_, rest)) = text.unwrap_or_default().split_once("SCHEDULED_UNTIL") else {
        return (None, None);
    };
    let Some(rhs) = rest.trim_start().strip_prefix(['=', ':']) else {
        return (Some(marker_token(rest)), None);
    };
    let value = rhs
        .trim_start()
        .trim_start_matches(|c: char| "\x60'\"([<{".contains(c));
    let bad = (Some(marker_token(value)), None);
    let Some(end) = instant_end(value) else {
        return bad;
    };
    let (raw, tail) = value.split_at(end);
    if tail
        .chars()
        .next()
        .is_some_and(|c| !c.is_whitespace() && !",;)]}>.\"'\x60".contains(c))
    {
        return bad;
    }
    let mut chars = tail.trim_start().chars();
    if let Some(first) = chars.next() {
        if first == ':'
            || first.is_numeric()
            || matches!(first, '.' | ',' | 'T' | 't') && chars.next().is_some_and(char::is_numeric)
        {
            return bad;
        }
    }
    let stamp = raw.replace(',', ".").replace('z', "Z");
    (Some(raw), parse_until_in(&stamp, zone))
}
pub fn resolve_deadline(reason: Option<&str>, until: Option<&str>) -> Result<Option<i64>, String> {
    resolve_deadline_in(reason, until, None)
}
pub fn resolve_deadline_in(
    reason: Option<&str>,
    until: Option<&str>,
    zone: Option<&str>,
) -> Result<Option<i64>, String> {
    if let Some(s) = until.map(str::trim).filter(|s| !s.is_empty()) {
        return parse_until_in(s, zone)
            .map(Some)
            .ok_or_else(|| format!("unparseable until {s:?}: expected ISO8601"));
    }
    match parse_scheduled_in(reason, zone) {
        (Some(raw), None) => Err(format!(
            "unreadable SCHEDULED_UNTIL marker {raw:?}: expected SCHEDULED_UNTIL=<ISO8601>"
        )),
        (_, t) => Ok(t),
    }
}
pub fn backfill_scheduled_deadlines(db: &Connection) -> rusqlite::Result<()> {
    backfill_in(db, None)
}
pub fn backfill_in(db: &Connection, zone: Option<&str>) -> rusqlite::Result<()> {
    check_write(db)?;
    let mut stmt = db.prepare(
        "SELECT t.id,e.payload FROM tasks t JOIN task_events e ON e.rowid=(
        SELECT MAX(rowid) FROM task_events WHERE task_id=t.id AND kind='scheduled')
        WHERE t.status='scheduled' AND t.scheduled_until IS NULL",
    )?;
    let rows = stmt
        .query_map([], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (id, payload) in rows {
        let Ok(value) = serde_json::from_str::<Value>(payload.as_deref().unwrap_or("")) else {
            continue;
        };
        if let (_, Some(t)) = parse_scheduled_in(value["reason"].as_str(), zone) {
            db.execute("UPDATE tasks SET scheduled_until=? WHERE id=? AND status='scheduled' AND scheduled_until IS NULL",params![t,id])?;
        }
    }
    Ok(())
}
pub fn wake_due_scheduled(tx: &Transaction<'_>, now: i64) -> rusqlite::Result<usize> {
    check_write(tx)?;
    let mut stmt=tx.prepare("SELECT id,scheduled_until,current_run_id FROM tasks WHERE status='scheduled' AND scheduled_until<=?")?;
    let rows = stmt
        .query_map([now], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, Option<i64>>(2)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (id, deadline, run) in &rows {
        if let Some(run) = run {
            tx.execute("UPDATE task_runs SET status='reclaimed',outcome='reclaimed',
                summary=COALESCE(summary,'invariant recovery on scheduled wake'),ended_at=?,
                claim_lock=NULL,claim_expires=NULL,worker_pid=NULL WHERE id=? AND task_id=? AND ended_at IS NULL",params![now,run,id])?;
        }
        let open: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM task_links l JOIN tasks p ON p.id=l.parent_id
            WHERE l.child_id=? AND p.status NOT IN ('done','archived'))",
            [id],
            |r| r.get(0),
        )?;
        let landing = if open { "todo" } else { "ready" };
        tx.execute("UPDATE tasks SET status=?,scheduled_until=NULL,current_run_id=NULL,consecutive_failures=0,
            last_failure_error=NULL WHERE id=?",params![landing,id])?;
        let payload = json!({"reason":SCHEDULED_WAKE_REASON,"status":landing,"deadline":deadline});
        tx.execute(
            "INSERT INTO task_events(task_id,kind,payload,created_at) VALUES(?,'unblocked',?,?)",
            params![id, payload.to_string(), now],
        )?;
    }
    Ok(rows.len())
}
pub fn schedule_task(
    db: &mut Connection,
    id: &str,
    reason: Option<&str>,
    expected_run_id: Option<i64>,
    until: Option<&str>,
) -> Result<bool, String> {
    schedule_task_in(db, id, reason, expected_run_id, until, None)
}
pub fn schedule_task_in(
    db: &mut Connection,
    id: &str,
    reason: Option<&str>,
    expected_run_id: Option<i64>,
    until: Option<&str>,
    zone: Option<&str>,
) -> Result<bool, String> {
    let deadline = resolve_deadline_in(reason, until, zone)?;
    park(db, id, reason, expected_run_id, deadline).map_err(|e| e.to_string())
}
fn park(
    db: &mut Connection,
    id: &str,
    reason: Option<&str>,
    expected: Option<i64>,
    deadline: Option<i64>,
) -> rusqlite::Result<bool> {
    check_write(db)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if tx.execute("UPDATE tasks SET status='scheduled',claim_lock=NULL,claim_expires=NULL,worker_pid=NULL,scheduled_until=?1
        WHERE id=?2 AND status IN ('todo','ready','running','blocked') AND (?3 IS NULL OR current_run_id=?3)",params![deadline,id,expected])?!=1{return Ok(false);}
    let now = now_epoch() as i64;
    let mut run: Option<i64> =
        tx.query_row("SELECT current_run_id FROM tasks WHERE id=?", [id], |r| {
            r.get(0)
        })?;
    if let Some(rid) = run {
        tx.execute("UPDATE task_runs SET status='scheduled',outcome='scheduled',summary=?,error=NULL,metadata=NULL,
            ended_at=?,claim_expires=NULL WHERE id=? AND task_id=? AND ended_at IS NULL",params![reason,now,rid,id])?;
        tx.execute("UPDATE tasks SET current_run_id=NULL WHERE id=?", [id])?;
    } else if reason.is_some_and(|s| !s.is_empty()) {
        tx.execute("INSERT INTO task_runs(task_id,profile,step_key,status,outcome,summary,error,metadata,started_at,ended_at)
            SELECT id,assignee,current_step_key,'scheduled','scheduled',?,NULL,NULL,?,? FROM tasks WHERE id=?",params![reason,now,now,id])?;
        run = Some(tx.last_insert_rowid());
    }
    let mut payload = json!({"reason":reason});
    if let Some(t) = deadline {
        payload["scheduled_until"] = json!(t);
    }
    tx.execute("INSERT INTO task_events(task_id,run_id,kind,payload,created_at) VALUES(?,?,'scheduled',?,?)",params![id,run,payload.to_string(),now])?;
    tx.commit()?;
    Ok(true)
}
crate::native::patterns::compiled!(MARKER_SEP_PATTERN, r#"\A(?:\s*[=:]\s*)"#);

crate::native::patterns::compiled!(MARKER_UNREAD_PATTERN, r#"\A(?:[.,:]?\d|:|[Tt]\d)"#);

crate::native::inputs::required! {
    Row {
        id,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn marker_boundary() {
        assert_eq!(
            parse_scheduled_marker(Some(
                "SCHEDULED_UNTIL : [1970-01-01T09:00:00,5+0900]. reason"
            ))
            .1,
            Some(0)
        );
        for bad in [
            "1970-01-01 9:20",
            "1970-02-31",
            "1970-01-01T09:00:00.1234567",
            "1970-01-01T09:00+9",
            "1970-01-01:00",
        ] {
            assert!(resolve_deadline(Some(&format!("SCHEDULED_UNTIL={bad}")), None).is_err());
        }
        assert_eq!(
            resolve_deadline(Some("SCHEDULED_UNTIL ?"), Some("1970-01-01T00:00Z")),
            Ok(Some(0))
        );
        assert_eq!(resolve_deadline(None, None), Ok(None));
    }
}
