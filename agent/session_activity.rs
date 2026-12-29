//! Session observations shared by background maintenance and live turns.
pub use crate::session_rules::activity::{
    bound_activity_description, normalize_activity_provenance, ActivityProvenance,
    ACTIVITY_DESCRIPTION_MAX,
};
use serde_json::{json, Map, Value};
use std::time::{Instant, SystemTime, UNIX_EPOCH};
pub const SESSION_ACTIVITY_HEARTBEAT_MIN_INTERVAL_SECONDS: f64 = 60.0;

pub fn is_terminal_compression_provenance(source: Option<&str>) -> bool {
    use ActivityProvenance::*;
    matches!(
        normalize_activity_provenance(source),
        AgentCompressionTimeout | AgentCompressionCooldown | AgentCompressionTurnhold
    )
}
pub fn compaction_persists_session_activity(trigger: Option<&str>, holder: Option<&str>) -> bool {
    match trigger {
        Some("cache_expiry") => false,
        Some("idle") => holder.is_some_and(|s| !s.is_empty()),
        _ => true,
    }
}
pub fn format_iteration_progress(count: usize, limit: Option<i64>) -> String {
    match limit.filter(|n| *n < isize::MAX as i64) {
        Some(n) => format!("iteration {count}/{n}"),
        None => format!("iteration {count}"),
    }
}
fn wall() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or_else(|e| -e.duration().as_secs_f64(), |d| d.as_secs_f64())
}

#[derive(Default)]
pub struct TurnClock {
    pub turn_started_at: Option<f64>,
    pub last_persist_mono: f64,
}
impl TurnClock {
    pub fn reset_session_activity_persist_window(&mut self) {
        self.last_persist_mono = 0.;
    }
    pub fn start_turn_clock(&mut self) {
        self.turn_started_at = Some(wall());
        self.reset_session_activity_persist_window();
    }
}

pub fn build_activity_snapshot(
    when: Option<f64>,
    description: Option<&str>,
    source: Option<&str>,
    now: Option<f64>,
    extra: Option<&Map<String, Value>>,
) -> Value {
    let desc = bound_activity_description(description);
    let prov = normalize_activity_provenance(source).as_str();
    let elapsed = when.and_then(|at| {
        format!("{:.1}", now.unwrap_or_else(wall) - at)
            .parse::<f64>()
            .ok()
    });
    let mut result = json!({"last_activity_at":when,"last_activity_description":desc,
    "last_activity_provenance":prov,"seconds_since_activity":elapsed,"last_activity_ts":when,
    "last_activity_desc":desc,"description":desc,"provenance":prov});
    if let Some(fields) = extra {
        result.as_object_mut().unwrap().extend(fields.clone());
    }
    result
}

pub struct AwakeIdleMeter {
    origin: Instant,
    last_wall: f64,
    last_mono: f64,
    asleep: f64,
}
impl Default for AwakeIdleMeter {
    fn default() -> Self {
        Self::new()
    }
}
impl AwakeIdleMeter {
    pub fn new() -> Self {
        Self::at(wall(), 0.)
    }
    pub fn at(wall: f64, mono: f64) -> Self {
        Self {
            origin: Instant::now(),
            last_wall: wall,
            last_mono: mono,
            asleep: 0.,
        }
    }
    pub fn measure(&mut self, idle: f64) -> f64 {
        self.measure_at(idle, wall(), self.origin.elapsed().as_secs_f64())
    }
    pub fn measure_at(&mut self, idle: f64, wall: f64, mono: f64) -> f64 {
        let interval = wall - self.last_wall;
        let sleep = (interval - (mono - self.last_mono)).max(0.);
        if idle < interval {
            self.asleep = 0.;
        }
        self.asleep = (self.asleep + sleep).min(idle + sleep).max(0.);
        self.last_wall = wall;
        self.last_mono = mono;
        (idle - self.asleep).max(0.)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn activity_aliases_preserve_unicode_and_overrides() {
        let extra = json!({"description":"override"});
        let snapshot = build_activity_snapshot(
            Some(4.),
            Some(&"花".repeat(121)),
            Some(" agent.compression "),
            Some(5.25),
            extra.as_object(),
        );
        assert_eq!(snapshot["seconds_since_activity"], 1.2);
        assert_eq!(snapshot["description"], "override");
        assert_eq!(snapshot["last_activity_desc"], "花".repeat(119) + "…");
        assert_eq!(snapshot["provenance"], "agent.compression");
    }
    #[test]
    fn new_activity_discards_old_sleep() {
        let mut meter = AwakeIdleMeter::at(100., 0.);
        assert_eq!(meter.measure_at(905., 1005., 5.), 5.);
        assert_eq!(meter.measure_at(910., 1010., 10.), 10.);
        assert_eq!(meter.measure_at(2., 1020., 20.), 2.);
        assert_eq!(meter.measure_at(7., 1025., 25.), 7.);
    }
    #[test]
    fn turn_reopens_persistence_window() {
        let mut turn = TurnClock {
            last_persist_mono: 30.,
            turn_started_at: None,
        };
        turn.start_turn_clock();
        assert_eq!(turn.last_persist_mono, 0.);
        assert!(turn.turn_started_at.is_some());
        assert_eq!(format_iteration_progress(2, Some(i64::MAX)), "iteration 2");
        assert_eq!(format_iteration_progress(2, Some(7)), "iteration 2/7");
        assert!(is_terminal_compression_provenance(Some(
            "agent.compression_turnhold"
        )));
        assert!(!is_terminal_compression_provenance(Some(
            "agent.compression"
        )));
    }
}
