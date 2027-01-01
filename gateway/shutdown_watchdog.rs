//! Deadline-based liveness probes. The runtime owns diagnostics and exit policy.
use std::{
    io,
    sync::mpsc::{self, RecvTimeoutError, Sender},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
pub const DEFAULT_LOOP_FLOOR_TIMER_INTERVAL_S: u64 = 5;
pub const DEFAULT_LOOP_WATCHDOG_INTERVAL_S: u64 = 30;
pub const DEFAULT_LOOP_WATCHDOG_TIMEOUT_S: u64 = 10;
pub const DEFAULT_LOOP_WATCHDOG_MAX_STRIKES: u32 = 3;
pub struct Watchdog {
    cancel: Sender<()>,
    thread: JoinHandle<()>,
}
impl Watchdog {
    pub fn is_alive(&self) -> bool {
        !self.thread.is_finished()
    }
    pub fn stop(&self) {
        let _ = self.cancel.send(());
    }
}
impl Drop for Watchdog {
    fn drop(&mut self) {
        self.stop()
    }
}
#[derive(Clone, Copy)]
pub struct ProbeConfig {
    pub interval: Duration,
    pub timeout: Duration,
    pub strikes: u32,
}
pub fn start_loop_liveness_watchdog(
    config: ProbeConfig,
    mut schedule: impl FnMut(Sender<()>) -> bool + Send + 'static,
    on_stall: impl FnOnce(u32) + Send + 'static,
) -> io::Result<Watchdog> {
    if config.interval.is_zero() || config.timeout.is_zero() || config.strikes == 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid watchdog limits",
        ));
    }
    let (cancel, rx) = mpsc::channel();
    let thread = thread::Builder::new()
        .name("gateway-loop-liveness-watchdog".into())
        .spawn(move || {
            let mut strikes = 0;
            while matches!(
                rx.recv_timeout(config.interval),
                Err(RecvTimeoutError::Timeout)
            ) {
                let (ack, probe) = mpsc::channel();
                let hold = ack.clone();
                if !schedule(ack) {
                    return;
                }
                let start = Instant::now();
                let success = loop {
                    if rx.try_recv().is_ok() {
                        return;
                    }
                    let left = config.timeout.saturating_sub(start.elapsed());
                    if left.is_zero() {
                        break probe.try_recv().is_ok();
                    }
                    if probe
                        .recv_timeout(left.min(Duration::from_millis(50)))
                        .is_ok()
                    {
                        break true;
                    }
                };
                drop(hold);
                if success {
                    strikes = 0;
                    continue;
                }
                strikes += 1;
                if strikes >= config.strikes {
                    if rx.try_recv().is_err() {
                        on_stall(strikes)
                    }
                    return;
                }
            }
        })?;
    Ok(Watchdog { cancel, thread })
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new("AMATERAS_HOME", InputType::Text, None)]
};

pub const DEFAULT_SHUTDOWN_WATCHDOG_GRACE_S: f64 = 60.0;
pub const DEFAULT_HEARTBEAT_INTERVAL_S: f64 = 30.0;
pub const FIRE_FORENSICS_BUDGET_S: f64 = 5.0;
pub const FIRE_SAMPLE_BUDGET_S: f64 = 2.0;
pub const DECISION_LOCK_S: f64 = 0.1;
pub const LOG_DRAIN_S: f64 = 1.0;

crate::native::inputs::required! {
    Out {
        snapshot,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Mem {
        mem_available_kib,
        mem_total_kib,
    }
    Memory {
        host_memory_pressure,
    }
    Out {
        snapshot || {},
    }
    Psi {
        memory => {},
    }
}

crate::native::inputs::assign! {
    Out {
        set_snapshot ["snapshot"],
    }
    Payload {
        set_mem ["mem"],
        set_oom ["oom"],
        set_start_time ["start_time"],
    }
}
