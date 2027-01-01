//! Preserve the next regular slot across a manually requested extra run.
use super::constants::is_recurring;
use super::jobs_normalize::truthy;
use super::jobs_time::{parse_aware, utc_iso};
use serde_json::{json, Value};

pub const RESTORE_KEY: &str = "manual_run_restore_at";
const CLAIM_KEY: &str = "extra_slot";
const SLOT_FIELDS: [&str; 3] = ["next_run_at", "pending_slot", RESTORE_KEY];
const MARKERS: [&str; 3] = ["manual_run_at", RESTORE_KEY, "manual_run_prompt"];

pub fn queued(job: &Value) -> bool {
    !job["manual_run_at"].is_null()
        && job["manual_run_at"] == job["next_run_at"]
        && job.get(RESTORE_KEY).is_some()
}
pub fn restore_target(job: &Value) -> Option<&str> {
    job[if queued(job) {
        RESTORE_KEY
    } else {
        "next_run_at"
    }]
    .as_str()
}
fn future_slot(value: &Value, now: f64) -> Option<&str> {
    value
        .as_str()
        .filter(|s| parse_aware(s).is_some_and(|t| t > now))
}
pub fn pending_slot(job: &Value, now: f64, manual_fire: bool) -> Option<&str> {
    if job["manual_run_at"] == job["next_run_at"] {
        future_slot(&job[RESTORE_KEY], now)
    } else if manual_fire {
        future_slot(&job["next_run_at"], now)
    } else {
        None
    }
}
pub fn stamp_claim(job: &mut Value, slot: &str) {
    job["fire_claim"][CLAIM_KEY] = json!(slot);
    job["next_run_at"] = json!(slot);
    if let Some(map) = job.as_object_mut() {
        map.remove(RESTORE_KEY);
    }
}
fn subset(job: &Value, keys: &[&str]) -> Value {
    Value::Object(
        keys.iter()
            .filter_map(|&field| job.get(field).map(|v| (field.into(), v.clone())))
            .collect(),
    )
}

pub fn claim_slot(
    job: &mut Value,
    now: f64,
    manual_fire: bool,
    save_manual_undo: bool,
    compute_next_run: impl FnOnce(&Value, &str, &Value) -> Option<String>,
) -> Option<Value> {
    let undo = save_manual_undo.then(|| subset(job, &SLOT_FIELDS));
    if let Some(obj) = job.as_object_mut() {
        obj.remove("pending_slot");
    }
    if let Some(slot) = pending_slot(job, now, manual_fire).map(str::to_owned) {
        stamp_claim(job, &slot);
    } else if is_recurring(job) {
        if let Some(next) = compute_next_run(&job["schedule"], &utc_iso(now), &job["timezone"])
            .filter(|s| !s.is_empty())
        {
            job["next_run_at"] = json!(next);
        }
    }
    undo
}

/// Apply under the store's fire fence, then save only if true. An intervening
/// schedule edit wins even if the claim itself still matches.
pub fn release_unstarted_manual_claim(job: &mut Value, claimed_job: &Value) -> bool {
    let claim = &claimed_job["fire_claim"];
    let Some(undo) = claimed_job["_unstarted_undo"].as_object() else {
        return false;
    };
    if !claim.is_object()
        || !truthy(&claim["by"])
        || truthy(&claimed_job["execution_id"])
        || job.get("id") != claimed_job.get("id")
        || job.get("id").is_none()
        || &job["fire_claim"] != claim
    {
        return false;
    }
    job["fire_claim"] = Value::Null;
    if SLOT_FIELDS
        .into_iter()
        .chain(["schedule", "timezone", "enabled", "state", "manual_run_at"])
        .all(|k| job.get(k) == claimed_job.get(k))
    {
        let map = job.as_object_mut().unwrap();
        for k in SLOT_FIELDS {
            map.remove(k);
            if let Some(v) = undo.get(k) {
                map.insert(k.into(), v.clone());
            }
        }
    }
    true
}
pub fn is_extra(job: &Value) -> bool {
    truthy(&job["fire_claim"][CLAIM_KEY])
}
pub fn held_markers(job: &Value) -> Value {
    if queued(job) {
        subset(job, &MARKERS)
    } else {
        json!({})
    }
}
pub fn reschedule(job: &mut Value, at: &str) {
    if queued(job) {
        job["manual_run_at"] = json!(at);
    }
    job["next_run_at"] = json!(at);
}
pub fn settle(
    job: &mut Value,
    now: &str,
    compute_next_run: impl FnOnce(&Value, &str, &Value) -> Option<String>,
) -> Result<(), &'static str> {
    if queued(job)
        || future_slot(
            &job["next_run_at"],
            parse_aware(now).ok_or("invalid settlement time")?,
        )
        .is_some()
    {
        return Ok(());
    }
    if job["schedule"]["kind"] == "once" {
        job["next_run_at"] = json!(now);
    } else if let Some(next) =
        compute_next_run(&job["schedule"], now, &job["timezone"]).filter(|s| !s.is_empty())
    {
        job["next_run_at"] = json!(next);
    }
    Ok(())
}
crate::native::inputs::fields! {
    @module result_inputs;
    Job {
        fire_claim,
        manual_run_at,
        next_run_at,
        schedule => {},
        timezone,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    ClaimedJob {
        execution_id,
        fire_claim,
        unstarted_undo ["_unstarted_undo"],
    }
}

crate::native::inputs::required! {
    ClaimedJob {
        id,
    }
    FireClaim {
        extra_slot,
    }
    Job {
        fire_claim,
        schedule,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Claim {
        by,
    }
}

crate::native::inputs::edits! {
    Job {
        pop_pending_slot remove ["pending_slot"] => null,
    }
}

crate::native::inputs::assign! {
    Job {
        set_fire_claim ["fire_claim"] => null,
        set_manual_run_at ["manual_run_at"],
        set_next_run_at ["next_run_at"],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn release_restores_exact_original_fields_unless_schedule_changed() {
        let mut job = json!({"id":"x","schedule":{"kind":"interval"},"next_run_at":utc_iso(1.0),"manual_run_at":utc_iso(1.0),"manual_run_restore_at":utc_iso(20.0),"fire_claim":{"by":"A"},"pending_slot":null});
        assert!(queued(&job));
        let undo = claim_slot(&mut job, 2.0, true, true, |_, _, _| panic!()).unwrap();
        assert!(is_extra(&job));
        assert_eq!(job["next_run_at"], utc_iso(20.0));
        let mut claimed = job.clone();
        claimed["_unstarted_undo"] = undo;
        let mut edited = job.clone();
        edited["timezone"] = Value::Null;
        assert!(release_unstarted_manual_claim(&mut edited, &claimed));
        assert_eq!(edited["next_run_at"], utc_iso(20.0));
        assert!(release_unstarted_manual_claim(&mut job, &claimed));
        assert!(queued(&job));
        assert!(job.get("pending_slot").is_some());
        assert!(!release_unstarted_manual_claim(&mut job, &claimed));
    }
    #[test]
    fn settle_does_not_consume_a_future_slot() {
        let mut job = json!({"schedule":{"kind":"once"},"next_run_at":utc_iso(60.0)});
        settle(&mut job, &utc_iso(0.0), |_, _, _| panic!()).unwrap();
        assert_eq!(job["next_run_at"], utc_iso(60.0));
        settle(&mut job, &utc_iso(61.0), |_, _, _| panic!()).unwrap();
        assert_eq!(job["next_run_at"], utc_iso(61.0));
    }
}
