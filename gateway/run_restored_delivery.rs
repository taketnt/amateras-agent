//! Startup admission is rechecked against the exact interrupted conversation.
use super::{
    delivery_ledger::{ledger_enabled, DeliveryLedger},
    restart_loop_guard::{check_and_record, GuardConfig},
};
use crate::cron::jobs_time::parse_aware;
use serde_json::{json, Value};
use std::{collections::HashSet, path::Path};

pub const AUTO_RESUME_REASONS: [&str; 3] =
    ["restart_timeout", "shutdown_timeout", "restart_interrupted"];

fn pending(e: &Value) -> bool {
    e["resume_pending"] == true && e["suspended"] != true
}
fn owed(config: &Value, ledger: Option<&DeliveryLedger<'_>>) -> Option<HashSet<String>> {
    if ledger_enabled(config) {
        ledger?.pending_resume_sessions().ok()
    } else {
        Some(HashSet::new())
    }
}
pub fn boot_owes_a_message(
    config: &Value,
    ledger: Option<&DeliveryLedger<'_>>,
    entries: Option<&[Value]>,
    restart_pending: bool,
    restore_queue_len: usize,
    db_failed: bool,
) -> bool {
    restart_pending
        || restore_queue_len > 0
        || db_failed
        || owed(config, ledger).is_none_or(|s| !s.is_empty())
        || entries.is_none_or(|items| items.iter().any(pending))
}
#[derive(Default)]
pub struct BootGuard {
    tripped: Option<bool>,
}
pub struct BootCheck<'a> {
    pub home: &'a Path,
    pub now: f64,
    pub guard: GuardConfig,
}
pub struct ResumeWindow {
    pub window: f64,
    pub now: f64,
}
impl BootGuard {
    /// Bind one instance to one boot and profile.
    pub fn resume_pending_candidates<'a>(
        &mut self,
        entries: &'a [Value],
        platform: Option<&str>,
        config: &Value,
        ledger: Option<&DeliveryLedger<'_>>,
        check: BootCheck<'_>,
    ) -> Option<Vec<&'a Value>> {
        let BootCheck { home, now, guard } = check;
        let owed = owed(config, ledger)?;
        let relay = super::relay::__init__::RelayConfig::from_config(config).unwrap_or_default();
        let candidates: Vec<_> = entries
            .iter()
            .filter(|e| {
                let origin = &e["origin"];
                pending(e)
                    && origin.is_object()
                    && origin["platform"] != "relay"
                    && e["resume_reason"]
                        .as_str()
                        .is_some_and(|r| AUTO_RESUME_REASONS.contains(&r))
                    && platform.is_none_or(|p| {
                        origin["platform"] == p
                            || (p == "relay"
                                && origin["platform"]
                                    .as_str()
                                    .is_some_and(|s| relay.fronts_platform(s)))
                    })
                    && e["session_key"]
                        .as_str()
                        .is_some_and(|k| !k.is_empty() && !owed.contains(k))
            })
            .collect();
        if !candidates.is_empty()
            && *self
                .tripped
                .get_or_insert_with(|| check_and_record(home, now, guard).unwrap_or(true))
        {
            return None;
        }
        Some(candidates)
    }
}
fn timestamp(e: &Value) -> &Value {
    let marked = &e["last_resume_marked_at"];
    if marked.is_null() || marked == "" || marked == 0 {
        &e["updated_at"]
    } else {
        marked
    }
}
pub fn resume_interruption_token(e: &Value) -> Value {
    let created = &e["created_at"];
    let conversation = if created.is_null() || created == "" {
        &e["session_id"]
    } else {
        created
    };
    json!([conversation, timestamp(e)])
}
pub fn resumable(
    entry: &Value,
    live: Option<&Value>,
    recheck: bool,
    timing: ResumeWindow,
    holds_admission: impl FnOnce(&str) -> bool,
    running: impl FnOnce(&str) -> bool,
    resolve: impl FnOnce(&Value) -> Option<Value>,
) -> Option<Value> {
    let ResumeWindow { window, now } = timing;
    let sid = entry["session_id"].as_str().filter(|s| !s.is_empty())?;
    let key = entry["session_key"].as_str().filter(|s| !s.is_empty())?;
    if recheck {
        let current = live?;
        if current["session_id"] != sid
            || !pending(current)
            || resume_interruption_token(current) != resume_interruption_token(entry)
        {
            return None;
        }
    }
    let stamp = timestamp(entry);
    let ts = stamp
        .as_f64()
        .or_else(|| stamp.as_str()?.trim().parse::<f64>().ok())
        .map(|n| if n > 10_000_000_000. { n / 1000. } else { n })
        .or_else(|| parse_aware(stamp.as_str()?.trim()));
    if !pending(entry)
        || holds_admission(sid)
        || (window > 0. && ts.is_some_and(|t| now - t > window))
        || running(key)
    {
        return None;
    }
    resolve(entry)
}
pub fn startup_resume_superseded(
    meta: &Value,
    entry: Option<&Value>,
    admitted: bool,
    authorized_human_waiting: bool,
    pending_slot: bool,
    started_at: Option<f64>,
) -> bool {
    let token = &meta["resume_interruption"];
    if token.is_null() {
        return false;
    }
    let Some(e) = entry else { return true };
    admitted
        || authorized_human_waiting
        || !pending_slot
        || !pending(e)
        || resume_interruption_token(e) != *token
        || (!meta["resume_session_id"].is_null() && meta["resume_session_id"] != e["session_id"])
        || (!meta["resume_claim_ts"].is_null()
            && (started_at.is_none() || meta["resume_claim_ts"].as_f64() != started_at))
}

#[test]
fn stale_interruption_recognizes_milliseconds_and_numeric_strings() {
    let now = 1_700_000_000.;
    for stamp in [
        json!(1_699_999_900_000_u64),
        json!("1699999900"),
        json!("1699999900000"),
    ] {
        let entry =
            json!({"session_id":"s","session_key":"k","resume_pending":true,"updated_at":stamp});
        assert!(resumable(
            &entry,
            None,
            false,
            ResumeWindow { window: 60., now },
            |_| false,
            |_| false,
            |_| Some(json!("route"))
        )
        .is_none());
    }
}

#[test]
fn relay_resume_respects_configuration_and_superseding_input() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let home = std::env::temp_dir().join(format!(
        "aa-resume-{}-{}-{}",
        std::process::id(),
        crate::cron::jobs_time::now_epoch(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir(&home).unwrap();
    let config = json!({"gateway":{"delivery_ledger":false,"relay_enabled":true,"relay_platforms":["slack"]}});
    let check = || BootCheck {
        home: &home,
        now: 100.,
        guard: GuardConfig::default(),
    };
    let entries = [
        json!({"session_id":"s","session_key":"k","updated_at":99,"origin":{"platform":"slack"},"resume_reason":"restart_timeout","resume_pending":true}),
    ];
    let mut guard = BootGuard::default();
    assert!(boot_owes_a_message(
        &config,
        None,
        Some(&entries),
        false,
        0,
        false
    ));
    assert!(guard
        .resume_pending_candidates(&entries, Some("line"), &config, None, check())
        .unwrap()
        .is_empty());
    assert_eq!(
        guard
            .resume_pending_candidates(&entries, Some("relay"), &config, None, check())
            .unwrap(),
        vec![&entries[0]]
    );
    let meta = json!({"resume_interruption":["s",99],"resume_claim_ts":5,"resume_session_id":"s"});
    let superseded = |admitted, waiting, ts| {
        startup_resume_superseded(&meta, Some(&entries[0]), admitted, waiting, true, Some(ts))
    };
    assert!(!superseded(false, false, 5.));
    assert!(superseded(true, false, 5.));
    assert!(superseded(false, true, 5.));
    assert!(superseded(false, false, 6.));
    std::fs::remove_dir_all(home).unwrap();
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Meta {
        resume_claim_ts,
        resume_interruption,
        resume_session_id,
    }
}
