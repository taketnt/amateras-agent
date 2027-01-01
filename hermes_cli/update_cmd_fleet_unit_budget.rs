//! Resolve systemd budgets locally and reconcile timed-out jobs without resubmission.
use crate::gateway::shutdown_forensics::parse_systemd_duration_to_us;
use std::{collections::BTreeMap, io, time::Duration};

pub const UNIT_JOB_STILL_RUNNING: i32 = 124;
const MAX_TIMEOUT: f64 = (i32::MAX / 1000 - 1) as f64;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Verb {
    Start,
    Stop,
    Restart,
}

pub fn unit_stop_start_budgets(properties: &str) -> (f64, f64) {
    let mut stop = 90.0;
    let mut start = 90.0;
    for (field, raw) in properties.lines().filter_map(|l| l.split_once('=')) {
        let raw = raw.trim();
        let us = if raw.bytes().all(|b| b.is_ascii_digit()) {
            raw.parse::<u64>().ok()
        } else {
            parse_systemd_duration_to_us(raw)
        };
        let Some(us) = us.filter(|n| *n > 0) else {
            continue;
        };
        let seconds = us as f64 / 1_000_000.0;
        match field {
            "TimeoutStopUSec" => stop = seconds,
            "TimeoutStartUSec" => start = seconds,
            _ => (),
        }
    }
    (stop, start)
}

pub fn systemd_restart_timeout(properties: &str, start_only: bool) -> f64 {
    let (stop, start) = unit_stop_start_budgets(properties);
    (start + 15.0 + if start_only { 0.0 } else { stop }).min(MAX_TIMEOUT)
}

pub fn unit_job_budget(properties: &str, verb: Verb) -> f64 {
    let (stop, start) = unit_stop_start_budgets(properties);
    (2.0 * stop + 30.0 + if verb == Verb::Stop { 0.0 } else { start }).min(900.0)
}

pub fn service_restart_sec(raw: &str, default: f64) -> f64 {
    let units = [("ms", 0.001), ("us", 0.000001), ("min", 60.0), ("s", 1.0)];
    raw.split_whitespace()
        .filter_map(|part| {
            let (number, scale) = units
                .iter()
                .find_map(|(suffix, scale)| part.strip_suffix(*suffix).map(|s| (s, *scale)))?;
            let value = number.parse::<f64>().ok()? * scale;
            value.is_finite().then_some(value)
        })
        .reduce(|a, b| a + b)
        .unwrap_or(default)
}

pub fn unit_job_state(raw: &str) -> BTreeMap<&str, &str> {
    raw.lines()
        .filter_map(|line| line.split_once('='))
        .collect()
}

fn settled_result(raw: &str, verb: Verb) -> Option<i32> {
    let state = unit_job_state(raw);
    let active = *state.get("ActiveState")?;
    if matches!(
        active,
        "" | "activating" | "deactivating" | "reloading" | "refreshing"
    ) || state.get("Job").is_some_and(|id| !id.is_empty())
    {
        return None;
    }
    let reached = match verb {
        Verb::Stop => matches!(active, "inactive" | "failed"),
        _ => active == "active",
    };
    Some(if reached { 0 } else { 1 })
}

/// Bound to one authorized service manager and unit. Never run shell input.
pub trait Unit {
    fn manage(&mut self, verb: Verb, timeout: Duration) -> io::Result<i32>;
    fn show(&mut self, fields: &str, timeout: Duration) -> io::Result<String>;
    fn elapsed(&self) -> Duration;
    fn sleep(&mut self, duration: Duration);
}

pub fn run_unit_job(host: &mut impl Unit, verb: Verb, timeout: Duration) -> io::Result<i32> {
    let started = host.elapsed();
    match host.manage(verb, timeout) {
        Err(e) if e.kind() == io::ErrorKind::TimedOut => (),
        other => return other,
    }
    let props = host
        .show("TimeoutStopUSec,TimeoutStartUSec", Duration::from_secs(5))
        .unwrap_or_default();
    let budget = timeout.max(Duration::from_secs_f64(unit_job_budget(&props, verb)));
    loop {
        let state = host
            .show("ActiveState,SubState,MainPID,Job", Duration::from_secs(10))
            .unwrap_or_default();
        if let Some(status) = settled_result(&state, verb) {
            return Ok(status);
        }
        if host.elapsed().saturating_sub(started) >= budget {
            return Ok(UNIT_JOB_STILL_RUNNING);
        }
        host.sleep(Duration::from_secs(1));
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    State {
        job ["Job"],
    }
}

pub const UNIT_JOB_HARD_CAP_S: f64 = 900.0;

crate::native::inputs::required! {
    Budgets {
        timeout_start_usec ["TimeoutStartUSec"],
        timeout_stop_usec ["TimeoutStopUSec"],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mixed_units_caps_and_defaults() {
        let props = "TimeoutStopUSec=1500000\nTimeoutStartUSec=2min";
        assert_eq!(systemd_restart_timeout(props, false), 136.5);
        assert_eq!(unit_job_budget(props, Verb::Stop), 33.0);
        assert_eq!(unit_job_budget("TimeoutStopUSec=1h", Verb::Restart), 900.0);
        assert_eq!(systemd_restart_timeout("", true), 105.0);
        assert_eq!(service_restart_sec("1min 5s 500ms", 1.0), 65.5);
        assert_eq!(service_restart_sec("infinity", 1.0), 1.0);
    }

    #[test]
    fn timed_out_job_is_polled_not_restarted() {
        struct Fake(Duration, usize);
        impl Unit for Fake {
            fn manage(&mut self, _: Verb, _: Duration) -> io::Result<i32> {
                self.1 += 1;
                Err(io::ErrorKind::TimedOut.into())
            }
            fn show(&mut self, _: &str, _: Duration) -> io::Result<String> {
                Ok(if self.0.is_zero() {
                    "ActiveState=active\nJob=3"
                } else {
                    "ActiveState=active\nJob="
                }
                .into())
            }
            fn elapsed(&self) -> Duration {
                self.0
            }
            fn sleep(&mut self, delta: Duration) {
                self.0 += delta;
            }
        }
        let mut host = Fake(Duration::ZERO, 0);
        assert_eq!(
            run_unit_job(&mut host, Verb::Restart, Duration::from_secs(1)).unwrap(),
            0
        );
        assert_eq!((host.0.as_secs(), host.1), (1, 1));
    }
}
