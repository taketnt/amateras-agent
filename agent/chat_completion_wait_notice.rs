//! Model wait notices. All time inputs are seconds on the same monotonic clock.
pub const NEAR_DEADLINE_SECS: f64 = 15.;
pub type Watchdog = (&'static str, f64);
fn near(w: Option<Watchdog>) -> bool {
    w.is_some_and(|(_, n)| n <= NEAR_DEADLINE_SECS)
}
pub fn wait_notice_text(
    model: &str,
    silence_secs: f64,
    phase: &str,
    watchdog: Option<Watchdog>,
) -> String {
    let lead = if near(watchdog) {
        "still waiting on"
    } else {
        "waiting on"
    };
    let n = silence_secs as i64;
    let phase = match phase {
        "first_event" => format!("{n}s waiting for the first provider event"),
        "reconnect" => format!("{n}s waiting for the first provider event after reconnect"),
        "pre_progress" => format!("provider stream open; {n}s without substantive model progress"),
        "post_event" => format!("provider stream active; {n}s without stream events"),
        "first_chunk" => format!("{n}s waiting for the first stream chunk"),
        _ => format!("stream open; {n}s without stream output"),
    };
    let mut out = format!("⏳ {lead} {model} — {phase}");
    if let Some((label, t)) = watchdog {
        out.push_str(&format!(
            " (auto-reconnect: {label} watchdog in {}s)",
            t.max(0.) as i64
        ));
    }
    out
}
#[derive(Clone, Copy, Debug)]
pub struct Deadlines {
    pub stale_timeout: f64,
    pub ttfb_timeout: Option<f64>,
    pub progress_timeout: f64,
    pub idle_timeout: Option<f64>,
    pub idle_requires_progress: bool,
}
impl Default for Deadlines {
    fn default() -> Self {
        Self {
            stale_timeout: f64::INFINITY,
            ttfb_timeout: None,
            progress_timeout: 0.,
            idle_timeout: None,
            idle_requires_progress: false,
        }
    }
}
#[derive(Default, Debug, Clone, Copy)]
pub struct Clock {
    pub call_start: f64,
    pub last_event: Option<f64>,
    pub last_progress: Option<f64>,
    pub retry_started: Option<f64>,
}
impl Deadlines {
    pub fn earliest(&self, c: Clock) -> Option<Watchdog> {
        let mut next = self
            .stale_timeout
            .is_finite()
            .then_some(("wall-clock stale", self.stale_timeout));
        let offset = (c.retry_started.unwrap_or(c.call_start) - c.call_start).max(0.);
        let other = match c.last_event {
            None => self.ttfb_timeout.map(|t| ("TTFB", offset + t)),
            Some(_) if self.progress_timeout > 0. && c.last_progress.is_none() => {
                Some(("first progress", offset + self.progress_timeout))
            }
            Some(t) if !self.idle_requires_progress || c.last_progress.is_some() => self
                .idle_timeout
                .map(|d| ("stream idle", (t - c.call_start).max(0.) + d)),
            _ => None,
        };
        if let Some((label, t)) = other.filter(|(_, t)| t.is_finite()) {
            if next.is_none_or(|(_, n)| t < n) {
                next = Some((label, t));
            }
        }
        next
    }
}
pub fn codex_watchdog_deadline(d: Deadlines, c: Clock, elapsed: f64) -> Option<Watchdog> {
    let (label, t) = d.earliest(c)?;
    (t > elapsed).then_some((label, t - elapsed))
}
#[derive(Default)]
pub struct WaitNoticeState {
    phase: Option<String>,
    watchdog_label: Option<&'static str>,
    near_shown: bool,
}
impl WaitNoticeState {
    pub fn reset(&mut self) {
        *self = Self::default();
    }
    pub fn should_emit(&mut self, phase: &str, watchdog: Option<Watchdog>) -> bool {
        let label = watchdog.map(|w| w.0);
        let emit = self.phase.as_deref() != Some(phase)
            || self.watchdog_label != label
            || near(watchdog) && !self.near_shown;
        self.phase = Some(phase.into());
        self.watchdog_label = label;
        self.near_shown |= near(watchdog);
        emit
    }
}
