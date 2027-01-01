//! Plan missed runs during the due scan. Book effects only after the schedule
//! update commits, so a failed save cannot record a skipped slot twice.
use super::jobs_normalize::truthy;
use super::{
    executions::Ledger,
    jobs_time::{grace_seconds_override, parse_aware},
    occurrences::record_catch_up_occurrence,
};
use serde_json::Value;
use std::path::Path;
const MAX_COUNTED_SLOTS: i64 = 1000;
pub const ONESHOT_GRACE_SECONDS: i64 = 120;

pub fn job_catches_up(job: &Value, profile_catch_up: bool) -> bool {
    if let Some(value) = job["catch_up"].as_bool() {
        return value;
    }
    if job["schedule"]["kind"] == "once" || grace_seconds_override(&job["grace_minutes"]).is_some()
    {
        return false;
    }
    profile_catch_up
}

pub fn count_missed_slots(
    first: &str,
    now: f64,
    mut following: impl FnMut(&str) -> Option<String>,
) -> i64 {
    let mut cursor = first.to_owned();
    let mut count = 0;
    while count < MAX_COUNTED_SLOTS && parse_aware(&cursor).is_some_and(|at| at <= now) {
        count += 1;
        match following(&cursor) {
            Some(next) if next != cursor => cursor = next,
            _ => break,
        }
    }
    count
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    Run,
    Skip,
    Retire,
    HeldByClaim,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MissedPlan {
    pub action: Action,
    pub next_run_at: Option<String>,
    pub first: String,
    pub missed: i64,
    pub detail: String,
}

impl MissedPlan {
    pub fn skip_dispatch(&self) -> bool {
        self.action != Action::Run
    }

    /// Invoke once after persisting next_run_at or retiring the job. The caller
    /// writes the one-shot diagnostic before retirement.
    pub fn on_saved(
        self,
        job: &Value,
        cron_dir: &Path,
        ledger: &mut Ledger,
        record_cron_missed: impl FnOnce(&Value),
    ) {
        match self.action {
            Action::HeldByClaim => return,
            Action::Skip | Action::Retire => record_cron_missed(job),
            Action::Run => {
                if let Err(e) = record_catch_up_occurrence(cron_dir) {
                    eprintln!("Failed to record cron catch-up: {e}");
                }
            }
        }
        if self.missed > 0 {
            let id = job["id"].as_str().unwrap_or_default();
            if let Err(e) =
                ledger.record_missed_occurrences(id, self.missed, Some(&self.first), &self.detail)
            {
                eprintln!("Could not record missed occurrences for {id}: {e}");
            }
        }
    }
}

/// The scheduler supplies the next occurrence from now and a successor
/// function anchored to each previous slot, using the same pinned zone.
pub fn fast_forward_missed_recurring(
    job: &Value,
    now: f64,
    grace: i64,
    profile_catch_up: bool,
    recompute_next: impl FnOnce() -> Option<String>,
    following: impl FnMut(&str) -> Option<String>,
) -> Option<MissedPlan> {
    let first = job["next_run_at"].as_str()?;
    if now - parse_aware(first)? <= grace as f64 {
        return None;
    }
    let next = recompute_next()?;
    let skip = parse_aware(&next)? > now && !job_catches_up(job, profile_catch_up);
    let count = count_missed_slots(first, now, following);
    let mut detail = if skip {
        format!("skipped, catch-up off; next run {next}")
    } else {
        "collapsed into one catch-up run".into()
    };
    if count >= MAX_COUNTED_SLOTS {
        detail.push_str("; counting stopped at 1000");
    }
    Some(MissedPlan {
        action: if skip { Action::Skip } else { Action::Run },
        next_run_at: Some(next),
        first: first.into(),
        missed: if skip { count } else { (count - 1).max(0) },
        detail,
    })
}

/// Hold and outage timestamps are supplied by the profile's store. A claim
/// made during an outage remains eligible for recovery.
pub fn retire_expired_oneshot(
    job: &Value,
    now: f64,
    hold_grace_start: Option<f64>,
    outage_covers: bool,
) -> Option<MissedPlan> {
    let first = job["next_run_at"].as_str()?;
    let due = parse_aware(first)?;
    let grace = ONESHOT_GRACE_SECONDS as f64;
    if now - due <= grace {
        return None;
    }
    let run = &job["run_claim"];
    let fire = truthy(&job["fire_claim"]);
    let claimed = truthy(run) || fire;
    let start = if claimed {
        due
    } else {
        hold_grace_start.unwrap_or(due)
    };
    if now - start <= grace
        || job_catches_up(job, true)
        || outage_covers
        || truthy(&run["outage"]) && !fire
    {
        return None;
    }
    Some(MissedPlan {
        action: if claimed {
            Action::HeldByClaim
        } else {
            Action::Retire
        },
        next_run_at: None,
        first: first.into(),
        missed: i64::from(!claimed),
        detail: "one-shot past its grace window; catch-up off".into(),
    })
}

crate::native::inputs::fields! {
    @module result_inputs;
    Job {
        catch_up,
        grace_minutes,
        id,
        schedule || {},
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Claim {
        outage,
    }
}

#[cfg(test)]
mod tests {
    use super::super::jobs_time::utc_iso;
    use super::*;
    use serde_json::json;
    #[test]
    fn catch_up_precedence_and_limits() {
        let mut job = json!({"schedule":{"kind":"cron"},"grace_minutes":0});
        assert!(!job_catches_up(&job, true));
        job["catch_up"] = json!(true);
        assert!(job_catches_up(&job, false));
        assert_eq!(
            count_missed_slots(&utc_iso(1.0), 5.0, |s| Some(s.into())),
            1
        );
        assert_eq!(
            count_missed_slots(&utc_iso(1.0), 5000.0, |s| Some(utc_iso(
                parse_aware(s)? + 1.0
            ))),
            1000
        );
    }
    #[test]
    fn collapse_or_skip_but_never_run_once_per_missed_slot() {
        let job = json!({"schedule":{"kind":"interval"},"next_run_at":utc_iso(60.0)});
        for (policy, action, count) in [(true, Action::Run, 3), (false, Action::Skip, 4)] {
            let plan = fast_forward_missed_recurring(
                &job,
                240.0,
                120,
                policy,
                || Some(utc_iso(300.0)),
                |s| Some(utc_iso(parse_aware(s)? + 60.0)),
            )
            .unwrap();
            assert_eq!(plan.action, action);
            assert_eq!(plan.missed, count);
        }
    }
    #[test]
    fn one_shot_observes_holds_claims_and_outages() {
        let mut job = json!({"schedule":{"kind":"once"},"next_run_at":utc_iso(0.0)});
        assert!(retire_expired_oneshot(&job, 121.0, Some(2.0), false).is_none());
        assert!(retire_expired_oneshot(&job, 121.0, None, true).is_none());
        assert_eq!(
            retire_expired_oneshot(&job, 121.0, None, false)
                .unwrap()
                .action,
            Action::Retire
        );
        job["run_claim"] = json!({"outage":true});
        assert!(retire_expired_oneshot(&job, 121.0, None, false).is_none());
        job["fire_claim"] = json!({"by":"owner"});
        assert_eq!(
            retire_expired_oneshot(&job, 121.0, None, false)
                .unwrap()
                .action,
            Action::HeldByClaim
        );
    }

    #[test]
    fn missed_occurrences_are_booked_only_after_schedule_save() {
        let mut ledger =
            Ledger::from_connection(rusqlite::Connection::open_in_memory().unwrap()).unwrap();
        let job = json!({"id":"test","schedule":{"kind":"once"},"next_run_at":utc_iso(60.0)});
        let plan = retire_expired_oneshot(&job, 600.0, None, false).unwrap();
        assert!(ledger.latest_execution("test").unwrap().is_none());
        let mut marked = false;
        plan.on_saved(&job, Path::new("."), &mut ledger, |_| marked = true);
        assert!(marked);
        let row = ledger.latest_execution("test").unwrap().unwrap();
        assert_eq!(row.status, "missed");
        assert_eq!(row.scheduled_instant, Some(utc_iso(60.0)));
    }
}
