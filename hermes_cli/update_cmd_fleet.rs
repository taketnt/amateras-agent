//! Reconcile profile obligations against a locally supplied live fleet.
use super::update_cmd_stale_survivors::{signal_stale_fleet_survivors, Fleet, Restart};
use serde_json::Value;
use std::{collections::BTreeSet, time::Duration};

pub use super::update_cmd_fleet_checkout::checkout_contains;
pub use super::update_cmd_fleet_gatewayless::host_owes_no_gateway_restart;
pub use super::update_cmd_fleet_unit_budget::{run_unit_job, unit_job_budget, Verb};

pub fn receipt_looks_unfinished(receipt: &Value) -> bool {
    let code = &receipt["exit_code"];
    (!code.is_null() && *code != 0)
        || matches!(
            receipt["outcome"].as_str(),
            Some("failed" | "partial" | "running")
        )
        || receipt["gateway_restart"]["incomplete"] == true
        || (receipt["stop_reason"]
            .as_str()
            .is_some_and(|s| !s.is_empty())
            && *code != 0
            && receipt["outcome"] != "success")
}

pub fn receipt_restart_phase_completed(receipt: &Value) -> Option<&str> {
    let restart = &receipt["gateway_restart"];
    if restart.as_object()?.is_empty()
        || restart["incomplete"] == true
        || restart["phase_error"]
            .as_str()
            .is_some_and(|s| !s.is_empty())
        || restart["phase_error"] == true
    {
        return None;
    }
    receipt["post_update"]["sha"]
        .as_str()
        .filter(|s| !s.is_empty())
}

fn external(row: &Value) -> bool {
    row["external"] == true || row["state"] == "external"
}

pub fn receipt_reports_stale_runtime(receipt: &Value, expected: &str) -> bool {
    if expected.is_empty() {
        return false;
    }
    let mismatch = |v: &Value| {
        v["code_sha"]
            .as_str()
            .is_some_and(|sha| !sha.is_empty() && sha != expected)
    };
    if let Some(fleet) = receipt["fleet"].as_array().filter(|v| !v.is_empty()) {
        return fleet
            .iter()
            .any(|row| !external(row) && (row["state"] == "stale" || mismatch(row)));
    }
    receipt_looks_unfinished(receipt)
        && receipt["plan"]["runtimes"]
            .as_array()
            .into_iter()
            .flatten()
            .any(mismatch)
}

fn profile(row: &Value) -> Option<&str> {
    row["profile"]
        .as_str()
        .filter(|p| !p.trim().is_empty() && *p != "unknown")
}

pub fn receipt_owed_gateways(
    receipt: &Value,
    pending_manual: &[Value],
) -> Option<BTreeSet<String>> {
    let mut owed = BTreeSet::new();
    for (rows, fleet) in [
        (&receipt["plan"]["runtimes"], false),
        (&receipt["pending_manual_serves"], false),
        (&receipt["carried_manual_serves"], false),
        (&receipt["fleet"], true),
    ] {
        if rows.is_null() {
            continue;
        }
        for row in rows.as_array()? {
            match row["kind"].as_str().or(fleet.then_some("gateway")) {
                Some("gateway") => {
                    owed.insert(profile(row)?.to_owned());
                }
                Some("serve" | "dashboard")
                    if matches!(
                        row["supervisor"].as_str(),
                        Some(
                            "manual-serve"
                                | "desktop"
                                | "desktop-ssh"
                                | "systemd"
                                | "launchd"
                                | "windows-service"
                                | "service"
                        )
                    ) && !pending_manual.contains(row) => {}
                _ => return None,
            }
        }
    }
    Some(owed)
}

pub fn fleet_covered_gateways(fleet: &[Value]) -> Option<BTreeSet<String>> {
    let mut set = BTreeSet::new();
    for row in fleet {
        set.insert(profile(row)?.to_owned());
        if !row["served_profiles"].is_null() {
            for entry in row["served_profiles"].as_array()? {
                set.insert(
                    entry
                        .as_str()
                        .filter(|p| !p.is_empty() && *p != "unknown")?
                        .to_string(),
                );
            }
        }
    }
    Some(set)
}

pub fn live_fleet_covers_receipt(
    expected: &str,
    receipt: &Value,
    pending_manual: &[Value],
    fleet: &[Value],
) -> bool {
    if expected.is_empty() {
        return false;
    }
    let Some(owed) = receipt_owed_gateways(receipt, pending_manual) else {
        return false;
    };
    if owed.is_empty() {
        return receipt["plan"]["runtimes"]
            .as_array()
            .is_some_and(|v| !v.is_empty());
    }
    !fleet.is_empty()
        && fleet
            .iter()
            .filter(|r| !external(r))
            .all(|r| r["state"] == "current" && r["code_sha"] == expected)
        && fleet_covered_gateways(fleet).is_some_and(|live| owed.is_subset(&live))
}

pub fn is_serve_or_dashboard_unit(unit: &str) -> bool {
    matches!(
        unit,
        "amateras-serve.service" | "amateras-dashboard.service"
    ) || unit.starts_with("amateras-serve-")
        || unit.starts_with("amateras-dashboard-")
}

pub fn is_amateras_gateway_unit(unit: &str) -> bool {
    unit == "amateras-gateway.service"
        || unit.starts_with("amateras-gateway-")
        || is_serve_or_dashboard_unit(unit)
}

pub fn service_unit_supports_graceful_restart(name: &str) -> bool {
    name == "amateras-gateway" || name.starts_with("amateras-gateway-")
}

pub fn gateway_drain_budget(seconds: Option<f64>) -> Duration {
    seconds
        .and_then(|s| Duration::try_from_secs_f64(s).ok())
        .unwrap_or_default()
        .max(Duration::from_secs(45))
}

/// The caller has already scoped inventory to its installation and authorized each target.
pub fn reconcile_survivors(
    rows: &[Value],
    state: &mut Restart,
    seconds: Option<f64>,
    host: &mut impl Fleet,
) -> Vec<u32> {
    let stale: Vec<_> = rows
        .iter()
        .filter(|row| {
            !external(row)
                && profile(row).is_some()
                && row["kind"] == "gateway"
                && row["owned"] == true
                && row["authorized"] == true
        })
        .cloned()
        .collect();
    signal_stale_fleet_survivors(&stale, state, gateway_drain_budget(seconds), host)
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new("AMATERAS_HOME", InputType::Text, None)]
};

pub fn matches_fresh_restart_supervisors(value: &str) -> bool {
    matches!(value, "systemd" | "launchd" | "service" | "s6")
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        code_sha,
        profile,
        state,
        supervisor,
    }
    Record {
        active_agents,
        active_work,
        pid,
    }
    Row {
        code_sha,
        profile,
        served_profiles || [],
        state,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Fields {
        expected_sha => "",
        inventory => "null",
    }
    Receipt {
        carried_manual_serves || [],
        exit_code,
        gateway_restart,
        outcome,
        pending_manual_serves || [],
        post_update || {},
        stop_reason,
    }
    RecoveryResult {
        serve_units || {},
        verified || [],
    }
    Runtime {
        code_sha,
        kind,
        profile,
        stopped_unmapped,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    GatewayRestart {
        incomplete_or_phase_error ["incomplete", "phase_error"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    GatewayRestart {
        incomplete,
        phase_error,
    }
    Inventory {
        runtimes,
        version,
    }
    Plan {
        runtimes || [],
    }
    PostUpdate {
        sha || "",
    }
}

crate::native::inputs::checks! {
    Entry {
        state_is_stale ["state"] eq => "stale",
    }
    GatewayRestart {
        has_incomplete ["incomplete"] truthy,
        has_phase_error ["phase_error"] truthy,
    }
    Record {
        has_active_work ["active_work"] truthy,
    }
    Row {
        state_is_current ["state"] eq => "current",
        state_is_not_current ["state"] ne => "current",
    }
    Runtime {
        has_stopped_unmapped ["stopped_unmapped"] truthy,
        kind_is_gateway ["kind"] eq => "gateway",
        kind_is_not_gateway ["kind"] ne => "gateway",
    }
}

crate::native::inputs::normalized! {
    Fields {
        expected_sha_strip ["expected_sha"] trim false false => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn peers_need_attested_coverage() {
        let receipt = json!({"plan":{"runtimes":[{"kind":"gateway","profile":"peer"}]}});
        let fleet = [
            json!({"profile":"main","served_profiles":["peer"],"state":"current","code_sha":"abc"}),
        ];
        assert!(live_fleet_covers_receipt("abc", &receipt, &[], &fleet));
        assert!(!live_fleet_covers_receipt("def", &receipt, &[], &fleet));
        assert!(!live_fleet_covers_receipt("abc", &receipt, &[], &[]));
    }

    #[test]
    fn unfinished_and_minimum_budget() {
        assert!(receipt_looks_unfinished(
            &json!({"exit_code":0,"gateway_restart":{"incomplete":true}})
        ));
        assert_eq!(gateway_drain_budget(Some(0.1)), Duration::from_secs(45));
    }
}
