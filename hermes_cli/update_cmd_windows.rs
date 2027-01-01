//! Interpret Windows inventory and sampled readiness without launching or stopping processes.
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

pub const VENV_HOLDERS_EXIT: i32 = 3;
pub const SERVICE_READY_TIMEOUT_S: u64 = 60;
pub const SERVICE_READY_PROBE_S: u64 = 5;
pub const RELAUNCH_VERIFY_TIMEOUT_S: u64 = 30;
pub const READY_INTERVAL_S: f64 = 0.4;
pub const READY_CONFIRM_S: f64 = 2.0;

pub fn amateras_holder_subcommand(argv: &[&str]) -> Option<String> {
    let entry = argv
        .first()?
        .trim_matches('"')
        .rsplit(['/', '\\'])
        .next()?
        .to_ascii_lowercase();
    if !matches!(entry.as_str(), "amateras" | "amateras.exe") {
        return None;
    }
    let mut i = 1;
    while let Some(token) = argv.get(i) {
        let name = token.split('=').next()?;
        if matches!(
            name,
            "--profile" | "-p" | "--config" | "--model" | "--provider" | "--session"
        ) {
            i += if token.contains('=') { 1 } else { 2 };
        } else if token.starts_with('-') {
            i += 1;
        } else {
            let subcommand = token.to_ascii_lowercase();
            return Some(
                if subcommand == "dashboard"
                    && argv
                        .get(i + 1)
                        .is_some_and(|s| s.eq_ignore_ascii_case("password"))
                {
                    "dashboard-password".into()
                } else {
                    subcommand
                },
            );
        }
    }
    None
}

pub fn windows_gateway_busy(pid: u32, reply: &Value) -> Result<bool, &'static str> {
    let error = "unverified active work";
    if pid == 0 || reply["pid"].as_u64() != Some(u64::from(pid)) {
        return Err(error);
    }
    let count = reply["active_agents"].as_u64().ok_or(error)?;
    let units = reply["active_work"].as_array().ok_or(error)?;
    if units.iter().any(|v| !v.is_object()) {
        return Err(error);
    }
    let safe = units
        .iter()
        .filter(|v| v["kind"] == "cron" && v["restart_safe"] == true)
        .count();
    Ok(count.max(units.len() as u64) > safe as u64)
}

pub fn original_process_is_alive(created: f64, observed: Result<Option<f64>, ()>) -> bool {
    match observed {
        Ok(None) => false,
        Ok(Some(current)) if current.is_finite() && created.is_finite() => {
            (current - created).abs() <= 0.001
        }
        _ => true,
    }
}

pub fn windows_cold_start_plan(
    installed: bool,
    desktop_owner: bool,
    attested_generation: Option<u64>,
) -> Option<Value> {
    if !installed || (desktop_owner && attested_generation.is_none()) {
        return None;
    }
    let mut token = json!({"resume_needed":true, "profiles":{}, "unmapped_pids":[],
        "unmapped":[], "cold_start_if_installed":true});
    if desktop_owner {
        token["attested_generation"] = json!(attested_generation);
    }
    Some(token)
}

pub fn pending_relaunch_pids(
    profiles: &Value,
    unmapped: &[Value],
    exists: impl Fn(u32) -> bool,
) -> Vec<u32> {
    let mapped = profiles.as_object().into_iter().flat_map(|m| m.values());
    let loose = unmapped
        .iter()
        .filter(|r| r["argv"].as_array().is_some_and(|a| !a.is_empty()))
        .map(|r| &r["pid"]);
    mapped
        .chain(loose)
        .filter_map(|v| v.as_u64().and_then(|n| n.try_into().ok()))
        .filter(|&pid| pid > 0 && exists(pid))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

pub fn service_retry_delay(attempt: u32) -> u64 {
    (60_u64 << attempt.min(6)).min(3600)
}

#[derive(Default)]
pub struct Readiness {
    since: BTreeMap<String, (u32, u64, f64)>,
    ready: BTreeMap<String, u32>,
    previous: Option<f64>,
}

impl Readiness {
    /// Samples carry (profile, pid, creation tick). A changed identity restarts confirmation.
    pub fn observe(
        &mut self,
        now: f64,
        deadline: f64,
        samples: &[(String, u32, u64)],
    ) -> &BTreeMap<String, u32> {
        if !now.is_finite()
            || !deadline.is_finite()
            || self.previous.is_some_and(|old| now < old)
            || now > deadline + READY_CONFIRM_S + READY_INTERVAL_S
        {
            self.since.clear();
            return &self.ready;
        }
        self.previous = Some(now);
        let mut taken: BTreeSet<u32> = self.ready.values().copied().collect();
        let mut seen = BTreeSet::new();
        for (profile, pid, tick) in samples {
            if *pid == 0
                || *tick == 0
                || profile.is_empty()
                || self.ready.contains_key(profile)
                || !taken.insert(*pid)
                || !seen.insert(profile.clone())
            {
                continue;
            }
            match self.since.get(profile).copied() {
                Some((old, born, first)) if old == *pid && born == *tick => {
                    if now - first >= READY_CONFIRM_S {
                        self.ready.insert(profile.clone(), *pid);
                    }
                }
                _ if now < deadline => {
                    self.since.insert(profile.clone(), (*pid, *tick, now));
                }
                _ => {
                    self.since.remove(profile);
                }
            }
        }
        self.since.retain(|name, _| seen.contains(name));
        &self.ready
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        ct,
        home,
        port,
        profile || "",
        purpose,
    }
    Info {
        exe,
        name,
        pid,
    }
    Reply {
        active_agents,
        active_work,
        pid,
    }
}

pub const SERVICE_RETRY_BASE_S: f64 = 60.0;
pub const SERVICE_RETRY_MAX_S: f64 = 3600.0;

crate::native::inputs::required! {
    Backoff {
        next_at,
    }
    Entry {
        host,
        pid,
    }
    Intended {
        identities,
        pause_id,
        profiles,
    }
    Ready {
        profiles,
        unmapped,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Entry {
        home ["home"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Ack {
        pausing_or_already_stopping ["pausing", "already_stopping"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Ack {
        already_stopping,
        pausing,
        pid,
    }
    Backoff {
        attempts || 0,
        next_at || 0,
    }
    Ident {
        pid,
    }
    Intended {
        baselines => [],
    }
    Probe {
        cold_start_profiles,
    }
}

crate::native::inputs::assign! {
    Entry {
        set_host ["host"],
    }
    Intended {
        set_stop_prepared ["stop_prepared"],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cli_flags_and_service_activity() {
        assert_eq!(
            amateras_holder_subcommand(&[
                "amateras.exe",
                "-p",
                "serve",
                "kanban",
                "--preserve-cache"
            ])
            .as_deref(),
            Some("kanban")
        );
        let reply =
            json!({"pid":3,"active_agents":1,"active_work":[{"kind":"cron","restart_safe":true}]});
        assert_eq!(windows_gateway_busy(3, &reply), Ok(false));
        assert!(windows_gateway_busy(4, &reply).is_err());
        assert!(windows_cold_start_plan(true, true, None).is_none());
    }

    #[test]
    fn transient_sighting_does_not_prove_ready() {
        let mut state = Readiness::default();
        let mut rows = [("a".into(), 9, 1)];
        assert!(state.observe(1.0, 8.0, &rows).is_empty());
        rows[0].2 = 2;
        assert!(state.observe(3.0, 8.0, &rows).is_empty());
        assert_eq!(state.observe(5.0, 8.0, &rows)["a"], 9);
    }
}
