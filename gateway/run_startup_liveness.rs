use super::shutdown_watchdog::{
    start_loop_liveness_watchdog, ProbeConfig, Watchdog, DEFAULT_LOOP_FLOOR_TIMER_INTERVAL_S,
    DEFAULT_LOOP_WATCHDOG_INTERVAL_S, DEFAULT_LOOP_WATCHDOG_MAX_STRIKES,
    DEFAULT_LOOP_WATCHDOG_TIMEOUT_S,
};
use serde_json::Value;
use std::{io, sync::mpsc::Sender, time::Duration};
#[derive(Default)]
pub struct Guards {
    pub floor_armed: bool,
    pub watchdog: Option<Watchdog>,
}
fn seconds(value: &Value, default: u64) -> Duration {
    value
        .as_f64()
        .and_then(|n| Duration::try_from_secs_f64(n).ok())
        .filter(|d| !d.is_zero())
        .unwrap_or(Duration::from_secs(default))
}
impl Guards {
    pub fn start_loop_liveness_guards(
        &mut self,
        config: &Value,
        arm: impl FnOnce(Duration) -> bool,
        schedule: impl FnMut(Sender<()>) -> bool + Send + 'static,
        on_stall: impl FnOnce(u32) + Send + 'static,
    ) -> io::Result<()> {
        if config["loop_watchdog"] == false {
            return Ok(());
        }
        if !self.floor_armed {
            self.floor_armed = arm(Duration::from_secs(DEFAULT_LOOP_FLOOR_TIMER_INTERVAL_S))
        }
        if !self.watchdog.as_ref().is_some_and(Watchdog::is_alive) {
            let limits = ProbeConfig {
                interval: seconds(
                    &config["loop_watchdog_probe_interval_s"],
                    DEFAULT_LOOP_WATCHDOG_INTERVAL_S,
                ),
                timeout: seconds(
                    &config["loop_watchdog_probe_timeout_s"],
                    DEFAULT_LOOP_WATCHDOG_TIMEOUT_S,
                ),
                strikes: config["loop_watchdog_max_strikes"]
                    .as_u64()
                    .and_then(|n| u32::try_from(n).ok())
                    .filter(|n| *n > 0)
                    .unwrap_or(DEFAULT_LOOP_WATCHDOG_MAX_STRIKES),
            };
            self.watchdog = Some(start_loop_liveness_watchdog(limits, schedule, on_stall)?)
        }
        Ok(())
    }
}
