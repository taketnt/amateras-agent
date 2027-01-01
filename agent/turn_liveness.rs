//! Observe a turn without cancelling a successor. The host compares the
//! sampled generation again at the point it commits an abort.
use serde_json::Value;
use std::{collections::BTreeMap, sync::mpsc, thread, time::Duration};
pub const DEFAULT_TURN_LIVENESS_TIMEOUT_S: f64 = 600.;
pub const DEFAULT_TURN_LIVENESS_POLL_S: f64 = 15.;
pub const MIN_TURN_LIVENESS_POLL_S: f64 = 0.01;
pub fn resolve_turn_liveness_settings(config: &Value) -> (Option<f64>, f64) {
    let section = &config["agent"]["turn_liveness"];
    let number = |k: &str, default: f64| {
        section[k]
            .as_f64()
            .or_else(|| section[k].as_str()?.trim().parse().ok())
            .filter(|n| n.is_finite())
            .unwrap_or(default)
    };
    let timeout = number("timeout_s", DEFAULT_TURN_LIVENESS_TIMEOUT_S);
    let poll = number("poll_s", DEFAULT_TURN_LIVENESS_POLL_S);
    (
        (timeout > 0.).then_some(timeout),
        if poll > 0. {
            poll
        } else {
            DEFAULT_TURN_LIVENESS_POLL_S
        },
    )
}
pub const STEER_PENDING: &str = "pending";
pub const STEER_CONSUMED: &str = "consumed";
pub const STEER_NEEDS_CONFIRMATION: &str = "needs_confirmation";
pub const STEER_UNKNOWN: &str = "unknown";
const COPY: [(&str, &str); 4] = [
    (
        STEER_CONSUMED,
        "Read by the model before the stall (do not resend)",
    ),
    (
        STEER_NEEDS_CONFIRMATION,
        "Sent to the model but unanswered. Do not resend. Check what changed first",
    ),
    (
        STEER_UNKNOWN,
        "Delivery could not be confirmed. Check the result before resending",
    ),
    (STEER_PENDING, "Not yet read. Kept queued and will run once"),
];
pub fn steer_evidence_notice(evidence: &str) -> Option<String> {
    let (_, text) = COPY
        .iter()
        .find(|(e, _)| *e == evidence && evidence != STEER_PENDING)?;
    Some(format!(
        "Queued correction steered into a turn that stopped. {text}."
    ))
}
pub type Tickets = BTreeMap<String, &'static str>;
pub fn resend_guidance(states: Option<&Tickets>) -> String {
    let Some(states) = states else {
        return "Queued corrections could not be confirmed. Check the conversation before sending anything again.".into();
    };
    if states.is_empty() {
        return "You can retry your message.".into();
    }
    COPY.iter()
        .filter_map(|(state, text)| {
            let keys = states
                .iter()
                .filter_map(|(key, s)| (s == state).then_some(key.as_str()))
                .collect::<Vec<_>>();
            (!keys.is_empty()).then(|| format!("{text}: {}.", keys.join(", ")))
        })
        .collect::<Vec<_>>()
        .join(" ")
}
#[derive(Clone, Copy, Debug)]
pub struct ActivitySnapshot {
    pub generation: u64,
    pub activity_ts: Option<f64>,
    pub idle_seconds: f64,
}
pub trait LivenessHost {
    fn activity(&self) -> Option<(u64, Option<f64>)>;
    fn warning(&mut self, text: &str);
    fn commit_abort(&mut self, snapshot: ActivitySnapshot, message: &str) -> bool;
    fn reconcile(&mut self) -> Option<Tickets>;
    fn deactivate(&mut self);
    fn record_abort(&mut self) {}
}
pub struct TurnLivenessWatchdog {
    timeout: f64,
    poll: Duration,
    wall: f64,
    mono: f64,
    asleep: f64,
    last: Option<u64>,
    done: bool,
}
impl TurnLivenessWatchdog {
    pub fn new(config: &Value, wall: f64, mono: f64) -> Option<Self> {
        let (timeout, interval) = resolve_turn_liveness_settings(config);
        let poll = Duration::try_from_secs_f64(interval.max(MIN_TURN_LIVENESS_POLL_S)).ok()?;
        Some(Self {
            timeout: timeout?,
            poll,
            wall,
            mono,
            asleep: 0.,
            last: None,
            done: false,
        })
    }
    /// False terminates scheduling, including when this turn has already ended.
    pub fn tick(&mut self, host: &mut dyn LivenessHost, wall: f64, mono: f64) -> bool {
        if self.done {
            return false;
        }
        let Some((generation, activity_ts)) = host.activity() else {
            self.done = true;
            return false;
        };
        let idle_seconds = activity_ts.map_or(0., |t| (wall - t).max(0.));
        let interval = wall - self.wall;
        if idle_seconds < interval {
            self.asleep = 0.;
        }
        self.asleep += (interval - (mono - self.mono)).max(0.);
        self.wall = wall;
        self.mono = mono;
        if idle_seconds - self.asleep < self.timeout {
            return true;
        }
        let secs = idle_seconds as u64;
        if self.last != Some(generation) {
            self.last = Some(generation);
            host.warning(&format!("⚠️ This turn stopped making progress ({secs}s without activity). Attempting recovery so the session can continue."));
        }
        let snapshot = ActivitySnapshot {
            generation,
            activity_ts,
            idle_seconds,
        };
        if !host.commit_abort(
            snapshot,
            &format!("Turn made no progress for {secs}s. Aborting to release the session."),
        ) {
            return true;
        }
        self.done = true;
        let states = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| host.reconcile()))
            .ok()
            .flatten();
        host.deactivate();
        host.warning(&format!("⚠️ Turn aborted by the liveness watchdog ({secs}s without activity). Lease renewal stopped so the session can be reclaimed. {}",resend_guidance(states.as_ref())));
        host.record_abort();
        false
    }
    /// Send a stop signal or drop the sender to cancel future polls.
    pub fn schedule(
        mut self,
        mut host: impl LivenessHost + Send + 'static,
        clock: impl Fn() -> (f64, f64) + Send + 'static,
    ) -> std::io::Result<mpsc::Sender<()>> {
        let (stop, receiver) = mpsc::channel();
        thread::Builder::new()
            .name("turn-liveness".into())
            .spawn(move || {
                while let Err(mpsc::RecvTimeoutError::Timeout) = receiver.recv_timeout(self.poll) {
                    let (wall, mono) = clock();
                    if !self.tick(&mut host, wall, mono) {
                        break;
                    }
                }
            })?;
        Ok(stop)
    }
}

crate::hermes_cli::config::readers! {
    Config {
        agent,
    }
    AgentCfg {
        turn_liveness,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    AgentCfg {
        turn_liveness,
    }
    Config {
        agent,
    }
}
