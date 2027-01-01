//! Recovery decisions with explicit scheduling, budget and connectivity evidence.
use super::error_classifier::{FailoverReason, TRANSIENT_REASONS};
use serde_json::Value;
use std::collections::HashMap;

pub fn auto_recovery_cycles(configured: i64) -> u32 {
    configured.clamp(0, u32::MAX as i64) as u32
}
fn jittered(attempt: u32, base: f64, cap: f64, ratio: f64, jitter: f64) -> f64 {
    let delay = (base * 2f64.powi(attempt.saturating_sub(1).min(63) as i32)).min(cap);
    delay * (1.0 + ratio * jitter.clamp(0.0, 1.0))
}
pub fn ladder_wait_seconds(cycle: u32, retry_after: Option<f64>, jitter: f64) -> f64 {
    retry_after
        .filter(|n| n.is_finite() && *n >= 0.0)
        .map(|n| n.min(120.0))
        .unwrap_or_else(|| jittered(cycle, 15.0, 60.0, 0.2, jitter))
}
pub fn ladder_eligible(total: u32, reason: FailoverReason, answer_streamed: bool) -> bool {
    total > 0 && TRANSIENT_REASONS.contains(&reason) && !answer_streamed
}
pub fn ladder_notice(platform: &str, wait: f64, cycle: u32, total: u32) -> String {
    let hint = match platform.to_lowercase().as_str() {
        "cli" | "tui" | "desktop" => "; press Esc to stop",
        "api_server" => "; cancel the request to stop",
        "cron" => "",
        _ => "; send /stop to cancel",
    };
    format!("⏳ Provider temporarily unavailable — retrying automatically in {wait:.0}s (cycle {cycle}/{total}){hint}")
}
pub fn offline_wait_seconds(config: &Value) -> f64 {
    let raw = &config["agent"]["offline_wait_minutes"];
    raw.as_f64()
        .or_else(|| raw.as_str()?.trim().parse().ok())
        .filter(|n| n.is_finite())
        .unwrap_or(360.0)
        .max(0.0)
        * 60.0
}
pub fn is_connect_failure(error: &Value) -> bool {
    let mut current = Some(error);
    while let Some(v) = current {
        if matches!(
            v["type"].as_str(),
            Some(
                "ConnectError"
                    | "ConnectTimeout"
                    | "ProxyError"
                    | "APIConnectionError"
                    | "gaierror"
                    | "ConnectionRefusedError"
            )
        ) {
            return true;
        }
        current = v
            .get("cause")
            .filter(|v| !v.is_null())
            .or_else(|| v.get("context"));
    }
    false
}
pub type Hop = (String, u16);
pub fn first_hop(base_url: &str, proxy: Option<&str>) -> Option<Hop> {
    let raw = proxy.filter(|p| !p.is_empty()).unwrap_or(base_url);
    let (scheme, rest) = raw.split_once("://").unwrap_or(("https", raw));
    let default = match scheme.to_ascii_lowercase().as_str() {
        "http" => 80,
        "https" => 443,
        "socks5" | "socks5h" | "socks4" => 1080,
        _ => return None,
    };
    let authority = rest.split(['/', '?', '#']).next()?.rsplit('@').next()?;
    let (host, port) = if let Some(ip) = authority.strip_prefix('[') {
        let (host, tail) = ip.split_once(']')?;
        host.parse::<std::net::Ipv6Addr>().ok()?;
        (
            host,
            if tail.is_empty() {
                None
            } else {
                Some(tail.strip_prefix(':')?)
            },
        )
    } else {
        let (h, p) = authority
            .split_once(':')
            .map_or((authority, None), |(h, p)| (h, Some(p)));
        if !h
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b".-_".contains(&c))
        {
            return None;
        }
        (h, p)
    };
    let port = match port {
        Some(v) => v.parse::<u16>().ok()?,
        None => default,
    };
    (!host.is_empty() && port > 0).then(|| (host.to_ascii_lowercase(), port))
}
pub fn poll_slice(polls: u32, jitter: f64) -> f64 {
    jittered(polls.saturating_add(1), 4.0, 12.0, 0.5, jitter)
}

#[derive(Default)]
pub struct ProbeState {
    probes: HashMap<Hop, (f64, Option<bool>)>,
    releases: HashMap<Hop, (f64, u32)>,
}
#[derive(Debug, PartialEq)]
pub enum Probe {
    Start { deadline: f64 },
    Pending,
    Cached(bool),
}

impl ProbeState {
    /// Only a scheduling signal. No socket is opened here.
    pub fn hop_reachable(&mut self, hop: &Hop, now: f64, newer_than: Option<f64>) -> Probe {
        self.probes
            .retain(|_, (start, result)| now - *start < if result.is_some() { 1.0 } else { 2.0 });
        if let Some(&(at, result)) = self.probes.get(hop) {
            match result {
                None => return Probe::Pending,
                Some(ok) if newer_than.map_or(!ok, |n| at > n) => return Probe::Cached(ok),
                _ => {}
            }
        }
        self.probes.insert(hop.clone(), (now, None));
        Probe::Start {
            deadline: now + 2.0,
        }
    }
    pub fn finish_probe(&mut self, hop: &Hop, started: f64, ok: bool) {
        if let Some((at, outcome)) = self.probes.get_mut(hop) {
            if *at == started && outcome.is_none() {
                *outcome = Some(ok);
            }
        }
    }
    pub fn reconnect_delay(&mut self, hop: &Hop, now: f64, jitter: f64) -> f64 {
        self.releases.retain(|_, (began, _)| now - *began <= 10.0);
        let (_, count) = self.releases.entry(hop.clone()).or_insert((now, 0));
        let slot = *count;
        *count = count.saturating_add(1);
        if slot == 0 {
            0.0
        } else {
            ((slot % 20) as f64 + jitter.clamp(0.0, 1.0)) * 0.5
        }
    }
}

#[derive(Default)]
pub struct Recovery {
    pub cycles_used: u32,
    pub offline_waited_s: f64,
    pub polls: u32,
    offline_since: Option<f64>,
}
#[derive(Debug, PartialEq)]
pub enum Decision {
    Decline,
    Interrupted,
    Redirect,
    Wait(f64),
    Resume,
}
#[derive(Debug, Clone, Copy)]
pub struct Charge {
    pub attempt: u32,
    pub remaining_s: f64,
}

impl Recovery {
    pub fn can_wait(
        &self,
        error: &Value,
        reason: FailoverReason,
        status: Option<u16>,
        streamed: bool,
        cap: f64,
    ) -> bool {
        cap > self.offline_waited_s
            && status.is_none()
            && TRANSIENT_REASONS.contains(&reason)
            && !streamed
            && is_connect_failure(error)
    }

    pub fn wait_for_network(
        &mut self,
        now: f64,
        cap: f64,
        reachable: bool,
        jitter: f64,
    ) -> Decision {
        if reachable && self.offline_since.is_none() {
            return Decision::Decline;
        }
        let started = *self.offline_since.get_or_insert(now);
        let spent = self.offline_waited_s + (now - started).max(0.0);
        if reachable || spent >= cap {
            self.offline_since = None;
            self.offline_waited_s = spent.min(cap);
            self.polls = 0;
            return if reachable {
                Decision::Resume
            } else {
                Decision::Decline
            };
        }
        let delay = poll_slice(self.polls, jitter).min(cap - spent);
        self.polls = self.polls.saturating_add(1);
        Decision::Wait(delay)
    }

    /// The host supplies a positive budget grant. A missing grant refuses another cycle.
    pub fn auto_recover_after_exhaustion(
        &mut self,
        total: u32,
        reason: FailoverReason,
        streamed: bool,
        charge: Option<Charge>,
        retry_after: Option<f64>,
        jitter: f64,
    ) -> Decision {
        if !ladder_eligible(total, reason, streamed) || self.cycles_used >= total {
            return Decision::Decline;
        }
        let Some(grant) = charge.filter(|c| c.remaining_s > 0.0) else {
            return Decision::Decline;
        };
        self.cycles_used += 1;
        Decision::Wait(
            ladder_wait_seconds(grant.attempt, retry_after, jitter).min(grant.remaining_s),
        )
    }
    pub fn finish_wait(interrupted: bool, redirect: bool, budget_still_valid: bool) -> Decision {
        if interrupted {
            Decision::Interrupted
        } else if redirect {
            Decision::Redirect
        } else if budget_still_valid {
            Decision::Resume
        } else {
            Decision::Decline
        }
    }
}

pub fn lookup_stop_hints(key: &str) -> Option<&'static str> {
    match key {
        "cli" | "tui" | "desktop" => Some("press Esc to stop"),
        "api_server" => Some("cancel the request to stop"),
        "cron" => Some(""),
        _ => None,
    }
}

pub const LADDER_BASE_DELAY_S: f64 = 15.0;
pub const LADDER_CAP_S: f64 = 60.0;
pub const RETRY_AFTER_CAP_S: f64 = 120.0;
pub const DEFAULT_OFFLINE_WAIT_MINUTES: f64 = 360.0;
pub const PROBE_TIMEOUT_S: f64 = 2.0;
pub const PROBE_SHARE_S: f64 = 1.0;
pub const RECONNECT_SPACING_S: f64 = 0.5;
pub const RECONNECT_STAGGER_CAP_S: f64 = 10.0;
