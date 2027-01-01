//! Profile and service recovery through an explicitly authorized local supervisor.
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

pub const PROFILE_RESTART_TIMEOUT: u64 = 90;
pub const VERIFY_TIMEOUT: u64 = 15;
pub const UNIT_RESTART_TIMEOUT: u64 = 60;

fn name(s: &str, limit: usize) -> bool {
    s.len() <= limit
        && s.starts_with(|c: char| c.is_ascii_alphanumeric())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
}

fn unit_base(unit: &str) -> Option<&str> {
    let base = unit.strip_suffix(".service").unwrap_or(unit);
    ["amateras-serve", "amateras-dashboard"]
        .iter()
        .any(|&prefix| {
            base == prefix
                || base
                    .strip_prefix(prefix)
                    .and_then(|s| s.strip_prefix('-'))
                    .is_some_and(|s| name(s, 64))
        })
        .then_some(base)
}

#[derive(Default)]
pub struct Recovery {
    pub profiles: BTreeSet<String>,
    pub supervisors: BTreeMap<String, String>,
    pub recover_serve: bool,
    pub skip_units: BTreeSet<String>,
}

pub fn parse_payload(payload: &Value) -> Result<Recovery, &'static str> {
    let mut plan = Recovery::default();
    for profile in payload["profiles"].as_array().ok_or("missing profiles")? {
        let p = profile
            .as_str()
            .filter(|p| name(p, 64))
            .ok_or("invalid profile")?;
        plan.profiles.insert(p.into());
    }
    if !payload["supervisors"].is_null() {
        for (p, v) in payload["supervisors"]
            .as_object()
            .ok_or("invalid supervisors")?
        {
            let s = v.as_str().ok_or("invalid supervisor")?;
            if !name(p, 64) || !name(s, 32) || s != s.to_ascii_lowercase() {
                return Err("invalid supervisor");
            }
            plan.supervisors.insert(p.clone(), s.into());
        }
    }
    let units = &payload["serve_units"];
    if !units.is_null() && !units.is_object() {
        return Err("invalid serve units");
    }
    plan.recover_serve = units["recover"] == true;
    if !units["skip"].is_null() {
        for raw in units["skip"].as_array().ok_or("invalid skip list")? {
            let (scope, unit) = if let Some(s) = raw.as_str() {
                s.split_once('/').unwrap_or(("", s))
            } else {
                (
                    raw["scope"].as_str().unwrap_or_default(),
                    raw["unit"].as_str().ok_or("invalid unit")?,
                )
            };
            if let Some(base) = unit_base(unit) {
                if scope.is_empty() {
                    plan.skip_units.insert(base.into());
                } else if matches!(scope, "user" | "system") {
                    plan.skip_units.insert(format!("{scope}/{base}"));
                }
            }
        }
    }
    Ok(plan)
}

pub trait Supervisor {
    fn served_profiles(&self) -> BTreeSet<String>;
    fn approve(&self, target: &str) -> bool;
    fn restart_profile(&mut self, profile: &str, timeout: u64) -> bool;
    fn active(&self, scope: &str, unit: &str, timeout: u64) -> bool;
    fn units(&self) -> Vec<(String, String)>;
    fn main_pid(&self, scope: &str, unit: &str) -> Option<u32>;
    fn restart_unit(&mut self, scope: &str, unit: &str, timeout: u64) -> bool;
    fn wait_one_second(&mut self);
}

pub fn systemd_unit_candidates(profile: &str) -> Vec<String> {
    if profile == "default" {
        [
            "amateras-gateway.service",
            "gateway.service",
            "gateway-default.service",
        ]
        .map(str::to_owned)
        .to_vec()
    } else if name(profile, 64) {
        vec![
            format!("amateras-gateway-{profile}.service"),
            format!("gateway-{profile}.service"),
        ]
    } else {
        Vec::new()
    }
}

pub fn restart_profiles(plan: &Recovery, host: &mut impl Supervisor) -> Value {
    let served = host.served_profiles();
    let group: Vec<_> = plan.profiles.intersection(&served).cloned().collect();
    let mut result = json!({"verified":[],"relaunch_attempted":[],"failed":[],"covered":{}});
    for p in &plan.profiles {
        let shared = group.len() > 1 && served.contains(p);
        if shared && p != &group[0] {
            continue;
        }
        let targets = if shared {
            group.as_slice()
        } else {
            std::slice::from_ref(p)
        };
        let bucket = if !targets.iter().all(|s| name(s, 64) && host.approve(s))
            || !host.restart_profile(p, PROFILE_RESTART_TIMEOUT)
        {
            "failed"
        } else if plan.supervisors.get(p).is_some_and(|s| s == "systemd")
            && systemd_unit_candidates(p)
                .iter()
                .any(|u| host.active("user", u, VERIFY_TIMEOUT))
        {
            "verified"
        } else {
            "relaunch_attempted"
        };
        if shared {
            result["covered"][p.as_str()] = json!(&group[1..]);
        }
        if let Some(rows) = result[bucket].as_array_mut() {
            rows.extend(targets.iter().cloned().map(Value::String));
        }
    }
    result
}

pub fn restart_serve_units(plan: &Recovery, host: &mut impl Supervisor) -> Value {
    let mut outcomes = BTreeMap::new();
    if plan.recover_serve {
        for (scope, unit) in host.units() {
            let Some(base) = unit_base(&unit) else {
                continue;
            };
            let key = format!("{scope}/{base}");
            if !matches!(scope.as_str(), "system" | "user")
                || !unit.ends_with(".service")
                || plan.skip_units.contains(&key)
                || plan.skip_units.contains(base)
                || outcomes.contains_key(&key)
                || !host.active(&scope, &unit, VERIFY_TIMEOUT)
            {
                continue;
            }
            let old = host.main_pid(&scope, &unit).unwrap_or(0);
            let mut verified = false;
            if old > 0
                && host.approve(&key)
                && host.restart_unit(&scope, &unit, UNIT_RESTART_TIMEOUT)
            {
                for attempt in 0..10 {
                    if host
                        .main_pid(&scope, &unit)
                        .is_some_and(|pid| pid != old && pid > 0)
                        && host.active(&scope, &unit, VERIFY_TIMEOUT)
                    {
                        verified = true;
                        break;
                    }
                    if attempt < 9 {
                        host.wait_one_second();
                    }
                }
            }
            outcomes.insert(key, verified);
        }
    }
    let mut verified = Vec::new();
    let mut failed = Vec::new();
    for (k, ok) in outcomes {
        if ok {
            verified.push(k);
        } else {
            failed.push(k);
        }
    }
    json!({"verified":verified,"failed":failed})
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[
        Input::new("AMATERAS_GATEWAY_LOCK_DIR", InputType::Text, None),
        Input::new("AMATERAS_HOME", InputType::Text, None),
        Input::new("XDG_STATE_HOME", InputType::Text, None),
    ]
};

crate::native::patterns::compiled!(SUPERVISOR_PATTERN, r#"\A(?:^[a-z0-9][a-z0-9_-]{0,31}$)\z"#);

crate::native::inputs::fields! {
    Payload {
        env_provenance,
        profiles,
        serve_units,
        supervisors,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Record {
        pid,
        profiles,
        role,
    }
}

pub const UNIT_SETTLE_ATTEMPTS: usize = 10;
pub const UNIT_SETTLE_DELAY: f64 = 1.0;

crate::native::inputs::required! {
    Entry {
        unit,
    }
    Result {
        failed,
        serve_units,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    RawServe {
        recover,
        skip || [],
    }
}

crate::native::inputs::assign! {
    Kwargs {
        set_creationflags ["creationflags"],
        set_start_new_session ["start_new_session"] => true,
    }
    Result {
        set_covered ["covered"],
        set_serve_units ["serve_units"],
    }
}

crate::native::inputs::checks! {
    RawServe {
        has_recover ["recover"] truthy,
    }
    Record {
        role_is_not_gateway ["role"] ne => "gateway",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scopes_are_not_interchangeable() {
        let plan = parse_payload(&json!({"profiles":["a","a"],"serve_units":{"recover":true,
            "skip":[{"scope":"user","unit":"amateras-serve-a.service"}]}}))
        .unwrap();
        assert_eq!(plan.profiles.len(), 1);
        assert!(plan.skip_units.contains("user/amateras-serve-a"));
        assert!(!plan.skip_units.contains("system/amateras-serve-a"));
        assert!(parse_payload(&json!({"profiles":["../bad"]})).is_err());
    }
}
