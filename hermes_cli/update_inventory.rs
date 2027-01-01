//! Runtime inventory and per-process restart evidence. No service actions are executed.
use super::update_fleet_scope::{home_in_update_scope, Scope};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

pub type Pids = BTreeSet<u32>;
pub type Services = BTreeSet<String>;

pub fn restart_mechanism(supervisor: &str) -> &'static str {
    match supervisor {
        "systemd" => "systemd",
        "launchd" => "launchd",
        "windows-service" => "windows-service",
        "desktop" => "desktop",
        "desktop-ssh" => "desktop-ssh",
        "manual-serve" => "respawn-argv",
        _ => "manual",
    }
}

pub fn describe_restart_mechanism(mechanism: &str, profile: &str) -> String {
    match mechanism {
        "systemd" => "systemctl restart after drain".into(),
        "launchd" => "launchctl kickstart after drain".into(),
        "windows-service" => "Windows service restart".into(),
        "desktop" => "Desktop relaunches its backend".into(),
        "desktop-ssh" => "Desktop reconnects over SSH".into(),
        "respawn-argv" => "Relaunch with the approved launch arguments".into(),
        _ if profile != "default" => format!("amateras -p {profile} gateway restart"),
        _ => "amateras gateway restart".into(),
    }
}

pub fn pid(row: &Value) -> Option<u32> {
    u32::try_from(row["pid"].as_u64()?).ok().filter(|n| *n > 0)
}

pub fn is_serve(row: &Value) -> bool {
    matches!(row["kind"].as_str(), Some("serve" | "dashboard"))
}

#[derive(Clone)]
pub struct UpdatePlan {
    pub install: Value,
    pub runtimes: Vec<Value>,
}

impl Default for UpdatePlan {
    fn default() -> Self {
        Self {
            install: json!({"install_method":"unknown","updatable_in_place":true,"update_mechanism":"amateras update",
                "expected_sha":null,"expected_version":null,"profiles":[]}),
            runtimes: Vec::new(),
        }
    }
}

impl UpdatePlan {
    pub fn from_dict(raw: &Value) -> Self {
        let mut plan = Self::default();
        for key in [
            "install_method",
            "updatable_in_place",
            "update_mechanism",
            "expected_sha",
            "expected_version",
            "profiles",
        ] {
            if let Some(value) = raw.get(key) {
                plan.install[key] = value.clone();
            }
        }
        for item in raw["runtimes"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|v| v.is_object())
        {
            let mut row = json!({"kind":item["kind"],"profile":item["profile"],"pid":pid(item),
                "supervisor":item["supervisor"].as_str().unwrap_or("manual"),
                "code_sha":item["code_sha"],"code_version":item["code_version"],
                "restart_via":item["restart_via"].as_str().unwrap_or(""),"detail":{}});
            for key in [
                "systemd_unit",
                "systemd_scope",
                "launchd_label",
                "launchd_domain",
                "create_time",
                "host",
                "port",
                "home",
            ] {
                if let Some(value) = item["detail"].get(key) {
                    row["detail"][key] = value.clone();
                }
            }
            plan.runtimes.push(row);
        }
        plan
    }

    pub fn to_dict(&self) -> Value {
        let mut out = self.install.clone();
        out["runtimes"] = json!(self.runtimes);
        out
    }
}

/// Provide verified host observations in socket, runtime-status, ledger order.
/// Only approved profile homes are considered. Raw argv and environment never enter receipts.
pub fn collect_runtime_inventory(install: &Value, observed: &[Value], scope: &Scope) -> UpdatePlan {
    let mut plan = UpdatePlan::from_dict(install);
    plan.runtimes.clear();
    let mut seen = Pids::new();
    for row in observed {
        let Some(home) = row["home"].as_str().map(Path::new) else {
            continue;
        };
        if !home_in_update_scope(home, scope) || row["verified"] != true {
            continue;
        }
        let Some(id) = pid(row) else { continue };
        if !(is_serve(row) || row["kind"] == "gateway") || !seen.insert(id) {
            continue;
        }
        let supervisor = if let Some(s) = row["supervisor"].as_str() {
            s
        } else if row["windows_service"] == true {
            "windows-service"
        } else if row["detail"]["launchd_label"].is_string() {
            "launchd"
        } else if row["detail"]["systemd_unit"].is_string() {
            "systemd"
        } else if is_serve(row) {
            "manual-serve"
        } else {
            "manual"
        };
        let mut record = row.clone();
        record["supervisor"] = json!(supervisor);
        record["restart_via"] = json!(restart_mechanism(supervisor));
        if !record["profile"].is_string() {
            record["profile"] = json!("default");
        }
        if !record["detail"].is_object() {
            record["detail"] = json!({});
        }
        record["detail"]["home"] = json!(home);
        plan.runtimes.push(record);
    }
    UpdatePlan::from_dict(&plan.to_dict())
}

pub fn unit_matches_profile(profile: &str, unit: &str, serve: bool) -> bool {
    let name = unit
        .strip_suffix(".service")
        .unwrap_or(unit)
        .rsplit('/')
        .next()
        .unwrap_or_default();
    let suffix = if profile == "default" {
        String::new()
    } else {
        format!("-{profile}")
    };
    let bases: &[&str] = if serve {
        &["amateras-serve", "amateras-dashboard"]
    } else {
        &["amateras-gateway", "ai.amateras.gateway", "gateway"]
    };
    bases.iter().any(|base| name == format!("{base}{suffix}"))
        || (!serve && profile == "default" && name == "gateway-default")
}

#[derive(Default)]
pub struct Evidence {
    pub failed: Services,
    pub restarted: Services,
    pub relaunched: Services,
    pub externally_supervised: Services,
    pub killed: Pids,
    pub stale_serves: Option<Pids>,
    pub failed_respawns: Pids,
    pub external_gateways: Pids,
    pub self_restart_pending: Pids,
    pub live: BTreeMap<String, Pids>,
}

impl Evidence {
    fn bookkeeping(&self, row: &Value) -> Option<&'static str> {
        let profile = row["profile"].as_str()?;
        let named = |names: &Services| {
            names
                .iter()
                .any(|n| unit_matches_profile(profile, n, is_serve(row)))
        };
        let stopped = pid(row).is_some_and(|id| self.killed.contains(&id));
        if is_serve(row) {
            if stopped {
                return Some("stopped");
            }
            if named(&self.failed) || pid(row).is_some_and(|p| self.failed_respawns.contains(&p)) {
                return Some("failed");
            }
            let owned = matches!(row["supervisor"].as_str(), Some("desktop" | "desktop-ssh"));
            if let Some(stale) = &self.stale_serves {
                if pid(row).is_some_and(|id| !stale.contains(&id)) {
                    return Some("restarted");
                }
                if owned {
                    return Some("deferred");
                }
            } else if !owned && named(&self.restarted) {
                return Some("restarted");
            }
            return Some("unaccounted");
        }
        if row["kind"] != "gateway" {
            return Some("unaccounted");
        }
        if self.relaunched.contains(profile) || self.externally_supervised.contains(profile) {
            return Some("restarted");
        }
        if stopped {
            return Some("stopped");
        }
        if named(&self.failed) {
            return Some("failed");
        }
        if named(&self.restarted) {
            return Some("restarted");
        }
        None
    }
}

pub fn match_runtime_outcomes(plan: &UpdatePlan, evidence: &Evidence) -> Vec<Value> {
    let mut unresolved = BTreeMap::<&str, usize>::new();
    for row in &plan.runtimes {
        if row["kind"] == "gateway" && evidence.bookkeeping(row).is_none() {
            *unresolved
                .entry(row["profile"].as_str().unwrap_or(""))
                .or_default() += 1;
        }
    }
    plan.runtimes
        .iter()
        .map(|row| {
            let profile = row["profile"].as_str().unwrap_or("");
            let verdict = evidence.bookkeeping(row).unwrap_or_else(|| {
                let Some(id) = pid(row) else {
                    return "unaccounted";
                };
                if !profile.is_empty()
                    && unresolved.get(profile) == Some(&1)
                    && evidence
                        .live
                        .get(profile)
                        .is_some_and(|live| !live.is_empty() && !live.contains(&id))
                {
                    return "restarted";
                }
                if evidence.external_gateways.contains(&id) {
                    return "external";
                }
                if evidence.self_restart_pending.contains(&id) {
                    return "restart_pending";
                }
                "unaccounted"
            });
            let mut result = json!({"kind":row["kind"],"profile":profile,"pid":pid(row),
            "mechanism":row["restart_via"],"outcome":verdict});
            for key in ["systemd_unit", "systemd_scope"] {
                if let Some(value) = row["detail"].get(key) {
                    result[key] = value.clone();
                }
            }
            result
        })
        .collect()
}

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    pub struct RuntimeRecord {
        kind: String,
        profile: String,
        pid: Option<i64> => null,
        supervisor: String => "manual",
        code_sha: Option<String> => null,
        code_version: Option<String> => null,
        restart_via: String => "",
        detail: serde_json::Map<String, serde_json::Value> => {},
    }
}

pub fn lookup_mechanism_descriptions(key: &str) -> Option<&'static str> {
    match key {
        "systemd" => Some("systemctl restart (drain-first SIGUSR1 when supported)"),
        "launchd" => Some("launchctl kickstart -k (drain-first, per-label domain)"),
        "desktop" => Some("Desktop app respawns its serve backend"),
        "windows-service" => Some("sc.exe stop before venv mutation, sc.exe start after update"),
        "respawn-argv" => Some("stop before code swap, relaunch with recorded launch args"),
        "desktop-ssh" => {
            Some("the remote Desktop that spawned it over SSH respawns it when it reconnects")
        }
        _ => None,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        runtimes,
    }
    Entry {
        argv || "",
        create_time,
        host || "",
        pid,
        port,
        profile || "default",
        purpose,
    }
    Record {
        code_sha,
        code_version,
    }
}

crate::native::inputs::required! {
    Detail {
        launchd_domain,
        systemd_unit,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Identity {
        sha,
        version,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_match_exactly_and_only_for_their_kind() {
        assert!(unit_matches_profile(
            "work",
            "user/amateras-gateway-work.service",
            false
        ));
        assert!(!unit_matches_profile(
            "work",
            "amateras-gateway-workbench",
            false
        ));
        assert!(!unit_matches_profile("work", "amateras-serve-work", false));
    }

    #[test]
    fn ambiguous_successor_cannot_clear_two_gateways() {
        let mut plan = UpdatePlan::from_dict(&json!({"runtimes":[
            {"kind":"gateway","pid":1,"profile":"p"},{"kind":"gateway","pid":2,"profile":"p"}]}));
        let mut e = Evidence::default();
        e.live.insert("p".into(), Pids::from([3]));
        assert_eq!(
            match_runtime_outcomes(&plan, &e)[0]["outcome"],
            "unaccounted"
        );
        plan.runtimes.pop();
        assert_eq!(match_runtime_outcomes(&plan, &e)[0]["outcome"], "restarted");
    }
}
