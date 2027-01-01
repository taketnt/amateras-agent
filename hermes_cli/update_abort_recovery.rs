//! Validate supervised restart receipts and account for surviving pre-update services.
use super::update_restart_recovery::{restart_profiles, restart_serve_units, Recovery, Supervisor};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

pub fn surviving_pre_update_serve_runtimes(plan: &[Value], ledger: Option<&[Value]>) -> Vec<Value> {
    let mut rows = BTreeMap::new();
    for r in plan {
        if !matches!(r["kind"].as_str(), Some("serve" | "dashboard")) {
            continue;
        }
        let Some(pid) = r["pid"].as_u64().filter(|p| *p > 0) else {
            continue;
        };
        let created = r["detail"]["create_time"].as_f64();
        if let Some(entries) = ledger {
            let Some(live) = entries.iter().find(|e| {
                e["pid"] == pid && matches!(e["purpose"].as_str(), Some("serve" | "dashboard"))
            }) else {
                continue;
            };
            if created
                .zip(live["create_time"].as_f64())
                .is_some_and(|(a, b)| (a - b).abs() >= 2.0)
            {
                continue;
            }
        }
        let mut row =
            json!({"pid":pid,"kind":r["kind"],"profile":r["profile"],"supervisor":r["supervisor"]});
        if r["detail"]["systemd_unit"].is_string() {
            row["systemd_unit"] = r["detail"]["systemd_unit"].clone();
            row["systemd_scope"] = r["detail"]["systemd_scope"].clone();
        }
        rows.insert(pid, row);
    }
    rows.into_values().collect()
}

fn names(v: &Value) -> Option<Vec<String>> {
    let mut list = v
        .as_array()?
        .iter()
        .map(|s| s.as_str().map(str::to_owned))
        .collect::<Option<Vec<_>>>()?;
    list.sort();
    Some(list)
}

pub fn validate_recovery(plan: &Recovery, skipped: &[String], response: &Value) -> Value {
    let mut out = json!({"requested":plan.profiles,"verified":[],"relaunch_attempted":[],
        "failed":plan.profiles,"skipped":skipped,"serve_units":{"verified":[],
        "failed":if plan.recover_serve {vec!["<unreadable>"]} else {Vec::<&str>::new()}}});
    let mut seen = BTreeSet::new();
    let mut buckets = BTreeMap::new();
    for key in ["verified", "relaunch_attempted", "failed"] {
        let Some(list) = names(&response[key]) else {
            return out;
        };
        if list.iter().any(|s| !seen.insert(s.clone())) {
            return out;
        }
        buckets.insert(key, list);
    }
    if seen != plan.profiles {
        return out;
    }
    for (key, list) in buckets {
        out[key] = json!(list);
    }
    let units = &response["serve_units"];
    if let (Some(ok), Some(bad)) = (names(&units["verified"]), names(&units["failed"])) {
        out["serve_units"] = json!({"verified":ok,"failed":bad});
    }
    out
}

pub fn recover_gateway_restart_after_abort(
    plan: &Recovery,
    skipped: &[String],
    host: &mut impl Supervisor,
) -> Value {
    let mut r = restart_profiles(plan, host);
    r["serve_units"] = restart_serve_units(plan, host);
    validate_recovery(plan, skipped, &r)
}

pub fn abort_recovery_is_complete(
    planned: &BTreeSet<String>,
    covered: &BTreeSet<String>,
    result: &Value,
    stale: &[Value],
) -> bool {
    !planned.is_empty()
        && planned.is_subset(covered)
        && [
            &result["failed"],
            &result["relaunch_attempted"],
            &result["serve_units"]["failed"],
        ]
        .iter()
        .all(|v| v.as_array().is_some_and(Vec::is_empty))
        && stale
            .iter()
            .all(|row| matches!(row["supervisor"].as_str(), Some("desktop" | "desktop-ssh")))
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        create_time,
        pid,
        purpose,
    }
    Result {
        failed,
        relaunch_attempted,
        serve_units || {},
    }
    Row {
        kind,
        pid,
        profile || "default",
        systemd_scope,
        systemd_unit,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Detail {
        create_time,
        systemd_scope,
        systemd_unit,
    }
    RecoveryResult {
        covered,
        failed,
        relaunch_attempted,
        serve_units,
        verified,
    }
}

crate::native::inputs::required! {
    Detail {
        systemd_unit,
    }
    Entry {
        pid,
    }
    RawServe {
        failed,
        verified,
    }
    Row {
        pid,
    }
    ServeUnits {
        failed,
        verified,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Result {
        failed_or_relaunch_attempted ["failed", "relaunch_attempted"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    RawServe {
        failed,
        verified,
    }
}

crate::native::inputs::assign! {
    Kwargs {
        set_creationflags ["creationflags"],
        set_start_new_session ["start_new_session"] => true,
    }
}

crate::native::inputs::checks! {
    Detail {
        has_systemd_unit ["systemd_unit"] truthy,
    }
    Row {
        supervisor_is_systemd ["supervisor"] eq => "systemd",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duplicate_profile_invalidates_entire_receipt() {
        let mut plan = Recovery::default();
        plan.profiles.insert("p".into());
        let r = validate_recovery(
            &plan,
            &[],
            &json!({"verified":["p"],"relaunch_attempted":["p"],"failed":[]}),
        );
        assert_eq!(r["failed"], json!(["p"]));
        assert!(!abort_recovery_is_complete(
            &plan.profiles,
            &plan.profiles,
            &r,
            &[]
        ));
    }

    #[test]
    fn missing_ledger_keeps_possible_survivors() {
        let rows = [json!({"kind":"serve","pid":10,"detail":{"create_time":5}})];
        let live = [json!({"purpose":"serve","pid":10,"create_time":7})];
        assert_eq!(surviving_pre_update_serve_runtimes(&rows, None).len(), 1);
        assert!(surviving_pre_update_serve_runtimes(&rows, Some(&live)).is_empty());
    }
}
