//! Post-update evidence reconciliation. Never signals, launches or migrates a process.
use super::{
    update_cmd_stale_survivors::stale_fleet_survivor_pids,
    update_inventory::{
        is_serve, match_runtime_outcomes, pid, Evidence, Pids, Services, UpdatePlan,
    },
};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::time::Duration;

pub const FLEET_PROBE_SETTLE_TIMEOUT_SECONDS: u64 = 120;
pub const SERVE_ONLY_REASON_PREFIX: &str = "serve/dashboard ";

pub fn fleet_row_identity_pending(row: &Value, before: Option<&Pids>) -> bool {
    row["state"] == "unknown"
        && row["code_sha"].as_str().is_none_or(str::is_empty)
        && before.is_some_and(|pids| pid(row).is_none_or(|id| !pids.contains(&id)))
}

pub fn restarted_units_gone(units: &[Value]) -> bool {
    !units.is_empty()
        && units.iter().all(|unit| {
            unit["LoadState"] == "loaded"
                && matches!(
                    unit["ActiveState"].as_str(),
                    Some("inactive" | "failed" | "dead")
                )
        })
}

pub enum Probe {
    Wait(Duration),
    Settled(Vec<Value>),
}

/// A caller supplies snapshots at its own cadence; no background timer or network probe is created.
pub fn collect_fleet_snapshot(
    mut rows: Vec<Value>,
    expected: bool,
    elapsed: Duration,
    before: Option<&Pids>,
    units: &[Value],
) -> Probe {
    if !expected {
        return Probe::Settled(rows);
    }
    let pending = rows.is_empty()
        || rows
            .iter()
            .any(|row| row["state"] == "down" || fleet_row_identity_pending(row, before));
    if !pending {
        return Probe::Settled(rows);
    }
    let deadline = Duration::from_secs(FLEET_PROBE_SETTLE_TIMEOUT_SECONDS);
    if elapsed < deadline && !restarted_units_gone(units) {
        return Probe::Wait(Duration::from_secs(2).min(deadline - elapsed));
    }
    for row in &mut rows {
        if fleet_row_identity_pending(row, before) {
            row["identity_pending"] = json!(true);
        }
    }
    Probe::Settled(rows)
}

pub fn live_gateway_pids_from_fleet(rows: &[Value]) -> BTreeMap<String, Pids> {
    let mut live = BTreeMap::<String, Pids>::new();
    for row in rows {
        if is_serve(row) || row["state"] == "down" || row["external"] == true {
            continue;
        }
        if let (Some(profile), Some(id)) =
            (row["profile"].as_str().filter(|s| !s.is_empty()), pid(row))
        {
            live.entry(profile.into()).or_default().insert(id);
        }
    }
    live
}

pub fn is_serve_unit(name: &str) -> bool {
    let unit = name.rsplit('/').next().unwrap_or_default();
    let unit = unit.strip_suffix(".service").unwrap_or(unit);
    ["amateras-serve", "amateras-dashboard"]
        .iter()
        .any(|prefix| {
            unit == *prefix
                || unit
                    .strip_prefix(*prefix)
                    .is_some_and(|tail| tail.starts_with('-'))
        })
}

#[derive(Default)]
pub struct Restart {
    pub evidence: Evidence,
    pub incomplete: bool,
    pub phase_errors: bool,
    pub before: Option<Pids>,
    pub stopped_unmapped: Pids,
    pub idle_gone: Pids,
    pub named_owed: bool,
    pub expected: bool,
}

pub fn settle_units_proven_current(
    restart: &mut Restart,
    rows: &[Value],
    main_pids: &BTreeMap<String, Pids>,
) -> Services {
    let Some(before) = &restart.before else {
        return Services::new();
    };
    let fresh: Pids = rows
        .iter()
        .filter(|r| r["state"] == "current" && r["external"] != true && !is_serve(r))
        .filter_map(pid)
        .filter(|p| !before.contains(p))
        .collect();
    let proven: Services = restart
        .evidence
        .failed
        .iter()
        .filter(|name| {
            !is_serve_unit(name)
                && main_pids
                    .get(*name)
                    .is_some_and(|ids| !ids.is_empty() && ids.is_subset(&fresh))
        })
        .cloned()
        .collect();
    for unit in &proven {
        restart.evidence.failed.remove(unit);
        restart.evidence.restarted.insert(unit.clone());
    }
    if !proven.is_empty() {
        restart.incomplete = restart.phase_errors || !restart.evidence.failed.is_empty();
    }
    proven
}

pub fn restart_phase_owes_gateway(restart: &Restart) -> bool {
    restart.incomplete
        && (restart.phase_errors
            || restart.evidence.failed.is_empty()
            || restart
                .evidence
                .failed
                .iter()
                .any(|unit| !is_serve_unit(unit)))
}

pub fn split_unaccounted(outcomes: &[Value]) -> (bool, Pids) {
    let mut gateway = false;
    let mut serves = Pids::new();
    for row in outcomes.iter().filter(|v| v["outcome"] == "unaccounted") {
        if is_serve(row) {
            if let Some(id) = pid(row) {
                serves.insert(id);
            }
        } else {
            gateway = true;
        }
    }
    (gateway, serves)
}

fn ids(pids: &Pids) -> String {
    pids.iter()
        .map(u32::to_string)
        .collect::<Vec<_>>()
        .join(", ")
}

pub fn owed_restart_reason(restart: &Restart, gateway: bool, stale: &Pids) -> String {
    let mut parts = Vec::new();
    if gateway {
        let mut text =
            "gateways may still run pre-update code or were stopped without a successor".to_owned();
        if !restart.stopped_unmapped.is_empty() {
            text.push_str(&format!(
                " (stopped PIDs {})",
                ids(&restart.stopped_unmapped)
            ));
        }
        text.push_str("; recover with amateras gateway restart");
        parts.push(text);
    }
    let units: Vec<_> = restart
        .evidence
        .failed
        .iter()
        .filter(|name| is_serve_unit(name))
        .map(|s| s.trim_end_matches(".service"))
        .collect();
    if !units.is_empty() {
        parts.push(format!(
            "{SERVE_ONLY_REASON_PREFIX}unit(s) {} were not restarted",
            units.join(", ")
        ));
    }
    if !stale.is_empty() {
        parts.push(format!(
            "{SERVE_ONLY_REASON_PREFIX}still running pre-update code: {}",
            ids(stale)
        ));
    }
    if !restart.evidence.failed_respawns.is_empty() {
        parts.push(format!(
            "{SERVE_ONLY_REASON_PREFIX}failed to relaunch: {}",
            ids(&restart.evidence.failed_respawns)
        ));
    }
    parts.join("; ")
}

/// Produce a receipt fragment, retaining follow-up work separately from the update result.
pub fn verify_fleet_after_update(
    restart: &mut Restart,
    plan: &UpdatePlan,
    rows: &[Value],
    main_pids: &BTreeMap<String, Pids>,
) -> Value {
    let proven = settle_units_proven_current(restart, rows, main_pids);
    restart.evidence.live = live_gateway_pids_from_fleet(rows);
    restart.evidence.external_gateways.extend(
        rows.iter()
            .filter(|r| r["external"] == true)
            .filter_map(pid),
    );
    let mut outcomes = match_runtime_outcomes(plan, &restart.evidence);
    for row in &mut outcomes {
        if row["kind"] == "gateway"
            && row["outcome"] == "unaccounted"
            && pid(row).is_some_and(|id| restart.idle_gone.contains(&id))
        {
            row["outcome"] = json!("stopped");
        }
    }
    let (missed, stale) = split_unaccounted(&outcomes);
    let gateway = missed
        || restart_phase_owes_gateway(restart)
        || restart.named_owed
        || !restart.stopped_unmapped.is_empty()
        || (restart.expected && rows.is_empty())
        || rows.iter().any(|r| {
            r["external"] != true
                && !is_serve(r)
                && (matches!(r["state"].as_str(), Some("stale" | "down"))
                    || r["identity_pending"] == true)
        });
    let mut reason = owed_restart_reason(restart, gateway, &stale);
    if reason.is_empty()
        && outcomes
            .iter()
            .any(|r| is_serve(r) && matches!(r["outcome"].as_str(), Some("unaccounted" | "failed")))
    {
        reason = format!("{SERVE_ONLY_REASON_PREFIX}verification incomplete");
    }
    let local: Vec<_> = rows
        .iter()
        .filter(|r| r["external"] != true && !is_serve(r))
        .cloned()
        .collect();
    let survivors = stale_fleet_survivor_pids(&local, &restart.evidence.self_restart_pending);
    restart.incomplete = !reason.is_empty();
    let follow_up = restart
        .incomplete
        .then(|| json!({"step":"gateway_restart","reason":reason}));
    json!({"gateway_owed":gateway,"incomplete":restart.incomplete,"runtime_outcomes":outcomes,
        "settled_units":proven,"stale_survivor_pids":survivors,"follow_up":follow_up})
}

crate::native::inputs::fields! {
    @module result_inputs;
    Row {
        code_sha,
        pid,
        profile,
        state,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Fields {
        expected_sha => "",
        inventory,
    }
    Props {
        active_state ["ActiveState"],
        load_state ["LoadState"],
        main_pid ["MainPID"] || 0,
    }
}

crate::native::inputs::required! {
    Fields {
        inventory,
    }
    Inventory {
        runtimes,
    }
    Outcome {
        outcome,
    }
}

crate::native::inputs::assign! {
    Outcome {
        set_outcome ["outcome"],
    }
    Row {
        set_identity_pending ["identity_pending"] => true,
    }
}

crate::native::inputs::checks! {
    Props {
        load_state_is_not_loaded ["LoadState"] ne => "loaded",
    }
    Row {
        has_code_sha ["code_sha"] truthy,
        state_is_current ["state"] eq => "current",
        state_is_not_down ["state"] ne => "down",
        state_is_not_unknown ["state"] ne => "unknown",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_unstamped_pid_waits_until_deadline() {
        let rows = vec![json!({"pid":2,"state":"unknown"})];
        let before = Pids::from([1]);
        assert!(matches!(
            collect_fleet_snapshot(rows.clone(), true, Duration::ZERO, Some(&before), &[]),
            Probe::Wait(_)
        ));
        let Probe::Settled(done) =
            collect_fleet_snapshot(rows, true, Duration::from_secs(120), Some(&before), &[])
        else {
            panic!()
        };
        assert_eq!(done[0]["identity_pending"], true);
    }

    #[test]
    fn empty_expected_snapshot_is_not_success() {
        let mut r = Restart {
            expected: true,
            ..Default::default()
        };
        let result =
            verify_fleet_after_update(&mut r, &UpdatePlan::default(), &[], &BTreeMap::new());
        assert_eq!(result["gateway_owed"], true);
    }

    #[test]
    fn serve_only_failure_never_requests_gateway_restart() {
        let mut r = Restart {
            incomplete: true,
            ..Default::default()
        };
        r.evidence.failed.insert("amateras-serve.service".into());
        let result =
            verify_fleet_after_update(&mut r, &UpdatePlan::default(), &[], &BTreeMap::new());
        assert_eq!(result["gateway_owed"], false);
        assert!(result["follow_up"]["reason"]
            .as_str()
            .unwrap()
            .starts_with(SERVE_ONLY_REASON_PREFIX));
    }
}
