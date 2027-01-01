//! Recurring slot identity, durable handoff markers, and duplicate suppression.
use super::jobs_time::{grace_seconds_override, parse_aware, parse_iso, utc_iso};
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, OpenOptions},
    hash::{BuildHasher, RandomState},
    io::{self, Write},
    path::Path,
};

use super::constants::{FIRE_CLAIM_SKEW_SECONDS, FIRE_CLAIM_TTL_SECONDS};

fn create_new(path: &Path, text: &str) -> io::Result<()> {
    let mut opts = OpenOptions::new();
    opts.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = opts.open(path)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()
}
fn marker(path: &Path) -> String {
    fs::read_to_string(path)
        .map(|s| s.trim_start_matches('\u{feff}').trim().to_owned())
        .unwrap_or_default()
}

pub fn spread_salt(cron_dir: &Path) -> String {
    let path = cron_dir.join("spread_salt");
    if !path.exists() {
        let salt = format!(
            "{:016x}{:016x}",
            RandomState::new().hash_one(0),
            RandomState::new().hash_one(1)
        );
        if let Err(e) = create_new(&path, &salt) {
            if e.kind() != io::ErrorKind::AlreadyExists {
                return String::new();
            }
        }
    }
    marker(&path)
}

/// Gap to the next scheduled instant in actual elapsed seconds, including
/// any DST transition. A caller may supply the cached cadence if necessary.
pub fn spread_grace_seconds(job: &Value, gap_seconds: Option<f64>) -> i64 {
    if let Some(n) = grace_seconds_override(&job["grace_minutes"]) {
        return n.max(120);
    }
    ((gap_seconds.unwrap_or(0.0) * 0.5) as i64).clamp(120, 7200)
}
pub fn spread_offset_seconds(
    job: &Value,
    instant: &str,
    cron_dir: &Path,
    gap_seconds: Option<f64>,
) -> i64 {
    let Some(instant) = scheduled_instant(instant) else {
        return 0;
    };
    let jitter = job["jitter_seconds"].as_i64().unwrap_or(0);
    if jitter <= 0
        || job["schedule"]["kind"] != "cron"
        || job["manual_run_at"] == job["next_run_at"]
    {
        return 0;
    }
    let cap = spread_grace_seconds(job, gap_seconds) - 60;
    let bound = jitter.min(cap.max(0));
    let key = format!(
        "{}|{}|{instant}",
        spread_salt(cron_dir),
        job["id"].as_str().unwrap_or_default()
    );
    let hash = Sha256::digest(key.as_bytes());
    (u64::from_be_bytes(hash[..8].try_into().unwrap()) % (bound as u64 + 1)) as i64
}
pub fn spread_holds(
    job: &mut Value,
    due_at: f64,
    now: f64,
    cron_dir: &Path,
    gap_seconds: Option<f64>,
) -> bool {
    let offset = spread_offset_seconds(
        job,
        job["next_run_at"].as_str().unwrap_or_default(),
        cron_dir,
        gap_seconds,
    );
    job["_spread_seconds"] = json!(offset);
    offset > 0 && now - due_at < offset as f64
}

pub fn scheduled_instant(value: &str) -> Option<String> {
    parse_iso(value).map(utc_iso).filter(|s| !s.is_empty())
}
pub fn completed_occurrence(db: &Connection, job: &Value, instant: &str) -> bool {
    let Some(utc) = scheduled_instant(instant) else {
        return false;
    };
    let earliest = parse_iso(&utc).unwrap() - FIRE_CLAIM_SKEW_SECONDS as f64;
    let id = job["id"].as_str().unwrap_or_default();
    let query = || -> rusqlite::Result<bool> {
        let mut stmt=db.prepare("SELECT id,finished_at,claimed_at FROM executions WHERE job_id=? AND scheduled_instant=? AND status='completed'")?;
        let mut rows = stmt.query(params![id, utc])?;
        while let Some(row) = rows.next()? {
            let finished = row
                .get::<_, Option<String>>(1)?
                .filter(|s| !s.is_empty())
                .or(row.get(2)?);
            if finished
                .as_deref()
                .and_then(parse_iso)
                .is_none_or(|t| t >= earliest)
            {
                eprintln!("Skipping completed cron occurrence {id} {utc}");
                return Ok(true);
            }
        }
        Ok(false)
    };
    query().unwrap_or_else(|err| {
        eprintln!("Cannot check completed occurrence for {id}: {err}");
        false
    })
}
pub fn redelivered_occurrence_taken(
    db: &Connection,
    job: &Value,
    occurrence: &str,
    current_instant: Option<&str>,
) -> rusqlite::Result<bool> {
    let Some(utc) = scheduled_instant(occurrence) else {
        return Ok(false);
    };
    if current_instant == Some(&utc) {
        return Ok(false);
    }
    let active:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM executions WHERE job_id=? AND scheduled_instant=? AND status IN ('claimed','running'))",
        params![job["id"].as_str().unwrap_or_default(),utc],|row|row.get(0))?;
    Ok(active || completed_occurrence(db, job, &utc))
}

pub fn pending_slot_stamp(next_run: &str, now: f64, machine_id: &str) -> Value {
    json!({"scheduled_at":next_run,"at":utc_iso(now),"by":machine_id})
}
pub fn unclaimed_pending_slot<'a>(
    job: &'a Value,
    now: f64,
    machine_id: &str,
    running_here: bool,
    owner_dead: bool,
) -> Option<&'a str> {
    if running_here || !matches!(job["schedule"]["kind"].as_str(), Some("cron" | "interval")) {
        return None;
    }
    let pending = &job["pending_slot"];
    let slot = pending["scheduled_at"].as_str()?;
    parse_aware(slot)?;
    let live = pending["at"]
        .as_str()
        .and_then(parse_aware)
        .is_some_and(|t| (0.0..FIRE_CLAIM_TTL_SECONDS as f64).contains(&(now - t)));
    if pending["by"] != machine_id && live && !owner_dead {
        return None;
    }
    Some(slot)
}
pub fn get_catch_up_occurrence_count(cron_dir: &Path) -> u64 {
    marker(&cron_dir.join("catch_up_occurrences"))
        .parse()
        .unwrap_or_default()
}
pub fn record_catch_up_occurrence(cron_dir: &Path) -> io::Result<()> {
    let next = get_catch_up_occurrence_count(cron_dir).saturating_add(1);
    let tmp = cron_dir.join(format!(".count_{:016x}", RandomState::new().hash_one(next)));
    create_new(&tmp, &next.to_string())?;
    let result = fs::rename(&tmp, cron_dir.join("catch_up_occurrences"));
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}

crate::native::inputs::fields! {
    @module result_inputs;
    Job {
        grace_minutes,
        jitter_seconds,
        manual_run_at,
        next_run_at,
        pending_slot,
    }
}

pub const SPREAD_TICK_SLACK_SECONDS: usize = 60;

crate::native::inputs::required! {
    Job {
        id,
        jitter_seconds,
    }
    Row {
        claimed_at,
        finished_at,
        id,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Pending {
        by,
        scheduled_at,
    }
    Schedule {
        expr,
        kind,
    }
}

crate::native::inputs::assign! {
    Job {
        set_spread_seconds ["_spread_seconds"],
    }
}

crate::native::inputs::checks! {
    Schedule {
        kind_is_not_cron ["kind"] ne => "cron",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn recovery_distinguishes_a_live_peer_and_a_dead_owner() {
        let instant = "2026-01-01T09:00:00+09:00";
        let job = json!({"schedule":{"kind":"interval"},"pending_slot":pending_slot_stamp(instant,1000.0,"a")});
        assert_eq!(
            unclaimed_pending_slot(&job, 1001.0, "b", false, false),
            None
        );
        assert_eq!(
            unclaimed_pending_slot(&job, 1001.0, "b", false, true),
            Some(instant)
        );
        assert_eq!(
            unclaimed_pending_slot(&job, 1300.0, "b", false, false),
            Some(instant)
        );
        assert_eq!(unclaimed_pending_slot(&job, 1001.0, "a", true, false), None);
        assert_eq!(
            unclaimed_pending_slot(&job, 1001.0, "a", false, false),
            Some(instant)
        );
    }
    #[test]
    fn suppresses_completed_slot_only_within_skew_window() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE executions(id TEXT,job_id TEXT,scheduled_instant TEXT,status TEXT,finished_at TEXT,claimed_at TEXT)").unwrap();
        let slot = utc_iso(1000.0);
        let job = json!({"id":"job"});
        db.execute(
            "INSERT INTO executions VALUES('e','job',?,'completed',?,NULL)",
            params![slot, utc_iso(939.0)],
        )
        .unwrap();
        assert!(!completed_occurrence(&db, &job, &slot));
        db.execute("UPDATE executions SET finished_at=?", [utc_iso(940.0)])
            .unwrap();
        assert!(completed_occurrence(&db, &job, &slot));
        assert!(!redelivered_occurrence_taken(&db, &job, &slot, Some(&slot)).unwrap());
        db.execute("UPDATE executions SET status='running'", [])
            .unwrap();
        assert!(redelivered_occurrence_taken(&db, &job, &slot, None).unwrap());
        assert!(scheduled_instant("2026-01-01T09:00").is_none());
    }
    #[test]
    fn jitter_uses_profile_salt_and_skips_manual_runs() {
        let dir =
            std::env::temp_dir().join(format!("aa-occ-{:x}", RandomState::new().hash_one("cron")));
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("spread_salt"), "salt").unwrap();
        let at = "2026-01-01T00:00:00Z";
        let mut job = json!({"id":"job","next_run_at":at,"schedule":{"kind":"cron"},"jitter_seconds":1000,"grace_minutes":0});
        assert_eq!(spread_offset_seconds(&job, at, &dir, None), 29);
        job["manual_run_at"] = json!(at);
        assert_eq!(spread_offset_seconds(&job, at, &dir, None), 0);
        record_catch_up_occurrence(&dir).unwrap();
        assert_eq!(get_catch_up_occurrence_count(&dir), 1);
        fs::remove_dir_all(dir).unwrap();
    }
}
