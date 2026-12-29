pub const INEFFECTIVE_BREAKER_STRIKES: i64 = 2;
pub const RAPID_REFILL_REASON: &str = "rapid_refill";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TriggerClass {
    Auto,
    Manual,
    Overflow,
    Provider,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trigger {
    Manual,
    TurnStartThreshold,
    PreApi,
    PostTool,
    Idle,
    EnginePreflight,
    Overflow,
    GatewayHygiene,
    CacheExpiry,
    BetweenTurns,
    ProactivePrune,
    Provider,
    Unknown,
}

impl Trigger {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Manual => "manual",
            Self::TurnStartThreshold => "turn_start_threshold",
            Self::PreApi => "pre_api",
            Self::PostTool => "post_tool",
            Self::Idle => "idle",
            Self::EnginePreflight => "engine_preflight",
            Self::Overflow => "overflow",
            Self::GatewayHygiene => "gateway_hygiene",
            Self::CacheExpiry => "cache_expiry",
            Self::BetweenTurns => "between_turns",
            Self::ProactivePrune => "proactive_prune",
            Self::Provider => "provider",
            Self::Unknown => "unknown",
        }
    }

    pub fn class(self) -> TriggerClass {
        match self {
            Self::Manual => TriggerClass::Manual,
            Self::Provider => TriggerClass::Provider,
            Self::Overflow => TriggerClass::Overflow,
            Self::Unknown => TriggerClass::Unknown,
            _ => TriggerClass::Auto,
        }
    }
}

impl From<&str> for Trigger {
    fn from(raw: &str) -> Self {
        match raw {
            "manual" => Self::Manual,
            "turn_start_threshold" => Self::TurnStartThreshold,
            "pre_api" => Self::PreApi,
            "post_tool" => Self::PostTool,
            "idle" => Self::Idle,
            "engine_preflight" => Self::EnginePreflight,
            "overflow" => Self::Overflow,
            "gateway_hygiene" => Self::GatewayHygiene,
            "cache_expiry" => Self::CacheExpiry,
            "between_turns" => Self::BetweenTurns,
            "proactive_prune" => Self::ProactivePrune,
            "provider" => Self::Provider,
            _ => Self::Unknown,
        }
    }
}

pub fn trigger_class(trigger: &str) -> TriggerClass {
    Trigger::from(trigger).class()
}

#[derive(Debug, Clone, Copy)]
pub struct GuardSnapshot {
    pub summary_failure_cooldown_until: f64,
    pub structural_no_op_backoff_until: f64,
    pub ineffective_count: i64,
    pub anti_thrash_recovery_deadline: f64,
    pub anti_thrash_recovery_seconds: f64,
    pub refill_tripped: bool,
}

impl Default for GuardSnapshot {
    fn default() -> Self {
        Self {
            summary_failure_cooldown_until: 0.,
            structural_no_op_backoff_until: 0.,
            ineffective_count: 0,
            anti_thrash_recovery_deadline: 0.,
            anti_thrash_recovery_seconds: 600.,
            refill_tripped: false,
        }
    }
}

#[derive(Debug, Default, PartialEq)]
pub struct GuardDecision {
    pub allow: bool,
    pub reason: Option<String>,
    pub remaining_seconds: f64,
    pub probe_released: bool,
    pub new_recovery_deadline: Option<f64>,
    pub new_ineffective_count: Option<i64>,
}

pub fn is_tripped(count: i64) -> bool {
    count >= INEFFECTIVE_BREAKER_STRIKES
}

fn delay(s: &GuardSnapshot, now: f64, ignore: bool) -> Option<(String, f64)> {
    [
        ("cooldown", s.summary_failure_cooldown_until, ignore),
        (
            "structural_backoff",
            s.structural_no_op_backoff_until,
            false,
        ),
    ]
    .into_iter()
    .find_map(|(reason, until, skip)| {
        let remaining = until - now;
        (!skip && remaining > 0.).then(|| (format!("{reason}:{remaining:.0}"), remaining))
    })
}

pub fn block_reason(s: &GuardSnapshot, now: f64, ignore: bool) -> Option<String> {
    if let Some((label, _)) = delay(s, now, ignore) {
        return Some(label);
    }
    if is_tripped(s.ineffective_count) {
        return Some("ineffective".into());
    }
    (s.refill_tripped && !ignore).then(|| RAPID_REFILL_REASON.to_owned())
}

/// Cooldowns are monotonic. Recovery deadlines can survive process restarts and use wall time.
pub fn evaluate_local(
    s: &GuardSnapshot,
    now_monotonic: f64,
    now_wall: f64,
    ignore_cooldown: bool,
) -> GuardDecision {
    if let Some((reason, remaining_seconds)) = delay(s, now_monotonic, ignore_cooldown) {
        return GuardDecision {
            reason: Some(reason),
            remaining_seconds,
            ..Default::default()
        };
    }
    let deadline = s.anti_thrash_recovery_deadline;
    if is_tripped(s.ineffective_count) {
        let window = s.anti_thrash_recovery_seconds;
        let arm = deadline <= 0. || deadline - now_wall > window;
        if !arm && now_wall >= deadline {
            return GuardDecision {
                allow: true,
                probe_released: true,
                new_recovery_deadline: Some(0.),
                new_ineffective_count: Some(1),
                ..Default::default()
            };
        }
        let until = if arm { now_wall + window } else { deadline };
        return GuardDecision {
            reason: Some("ineffective".into()),
            remaining_seconds: (until - now_wall).max(0.),
            new_recovery_deadline: arm.then_some(until),
            ..Default::default()
        };
    }
    let blocked = s.refill_tripped && !ignore_cooldown;
    GuardDecision {
        allow: !blocked,
        reason: blocked.then(|| RAPID_REFILL_REASON.into()),
        new_recovery_deadline: (deadline != 0.).then_some(0.),
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn repeated_failure_arms_once_then_releases_one_probe() {
        let mut s = GuardSnapshot {
            ineffective_count: 2,
            refill_tripped: true,
            ..Default::default()
        };
        let d = evaluate_local(&s, 100., 4000., false);
        assert_eq!(d.new_recovery_deadline, Some(4600.));
        s.anti_thrash_recovery_deadline = 4600.;
        assert_eq!(evaluate_local(&s, 101., 4599., false).remaining_seconds, 1.);
        let probe = evaluate_local(&s, 102., 4600., false);
        assert!(probe.allow && probe.probe_released);
        assert_eq!(probe.new_ineffective_count, Some(1));
        assert_eq!(
            evaluate_local(&s, 103., 3000., false).new_recovery_deadline,
            Some(3600.)
        );
    }
    #[test]
    fn trigger_names_are_stable() {
        for raw in [
            "manual",
            "turn_start_threshold",
            "pre_api",
            "post_tool",
            "idle",
            "engine_preflight",
            "overflow",
            "gateway_hygiene",
            "cache_expiry",
            "between_turns",
            "proactive_prune",
            "provider",
            "unknown",
        ] {
            assert_eq!(Trigger::from(raw).as_str(), raw);
        }
        assert_eq!(Trigger::from("other"), Trigger::Unknown);
    }

    #[test]
    fn manual_override_preserves_structural_backoff() {
        let s = GuardSnapshot {
            summary_failure_cooldown_until: 45.,
            structural_no_op_backoff_until: 22.,
            refill_tripped: true,
            ..Default::default()
        };
        assert_eq!(block_reason(&s, 20., false).as_deref(), Some("cooldown:25"));
        assert_eq!(
            block_reason(&s, 20., true).as_deref(),
            Some("structural_backoff:2")
        );
        assert!(evaluate_local(&s, 22., 1., true).allow);
        assert_eq!(trigger_class("future"), TriggerClass::Unknown);
        assert_eq!(trigger_class("pre_api"), TriggerClass::Auto);
    }
}
