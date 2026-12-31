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
// Local input has no reconnect policy. Keep the terminal status short and
// do not include any request or provider-controlled text.
pub(crate) fn stdio_notice(silence: f64, seen: bool, watchdog: Option<Watchdog>) -> String {
    let phase = if seen { "next chunk" } else { "first reply" };
    let lead = if near(watchdog) {
        "Still waiting"
    } else {
        "Waiting"
    };
    let mut line = format!("{lead} for {phase} ({}s)", silence as u64);
    if let Some((kind, left)) = watchdog {
        let limit = if kind == "total" { "total" } else { "idle" };
        line.push_str(&format!(" — {limit} timeout in {}s", left.max(0.) as u64));
    }
    line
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
    pub fn for_request(
        policy: &crate::run_agent::WaitPolicy<'_>,
        request: &serde_json::Value,
    ) -> Result<Self, String> {
        use super::chat_completion_helpers::{
            bounded_codex_timeout, estimate_request_context_tokens,
            openai_codex_stale_timeout_floor, CODEX_FIRST_PROGRESS_TIMEOUT_SECONDS,
        };
        let mut result = Self {
            stale_timeout: policy.non_stream_stale(request)?,
            ..Default::default()
        };
        if !policy.codex_responses {
            return Ok(result);
        }
        let tokens = estimate_request_context_tokens(request);
        let local = super::process_transport::is_local_server(policy.transport);
        let effort = policy.effort_floor();
        let idle_default = effort.max(match tokens {
            100001.. => 180.,
            50001.. => 120.,
            10001.. => 60.,
            _ => 12.,
        });
        let first = policy.seconds("AMATERAS_CODEX_TTFB_TIMEOUT_SECONDS");
        let mut ttfb = first.unwrap_or(120.);
        if !local {
            result.stale_timeout = bounded_codex_timeout(
                result.stale_timeout,
                tokens,
                policy
                    .seconds("AMATERAS_CODEX_HARD_TIMEOUT_SECONDS")
                    .unwrap_or(1500.),
            );
            let strict = policy
                .env
                .get("AMATERAS_CODEX_TTFB_STRICT")
                .is_some_and(|s| {
                    matches!(
                        s.trim().to_ascii_lowercase().as_str(),
                        "true" | "yes" | "on" | "1"
                    )
                });
            let scale_at = policy
                .seconds("AMATERAS_CODEX_TTFB_DISABLE_ABOVE_TOKENS")
                .unwrap_or(10000.);
            if ttfb > 0. && !strict && scale_at > 0. && tokens as f64 >= scale_at {
                ttfb = ttfb.max(idle_default)
            }
            if let Some(cap) = policy
                .seconds("AMATERAS_CODEX_TTFB_MAX_SECONDS")
                .filter(|v| *v > 0.)
            {
                ttfb = ttfb.min(cap)
            }
        } else if first.is_none() {
            ttfb = ttfb.max(policy.timeouts.local_stale(policy.env))
        }
        if first.is_none() {
            ttfb = ttfb.max(effort)
        }
        result.ttfb_timeout = (ttfb > 0.).then_some(ttfb);
        let idle = policy.seconds("AMATERAS_CODEX_EVENT_STALE_TIMEOUT_SECONDS");
        result.idle_timeout = Some(idle.unwrap_or(idle_default)).filter(|s| *s > 0.);
        if !local
            && policy.openai_codex_backend
            && openai_codex_stale_timeout_floor(tokens) > 0.
            && idle.is_none()
        {
            result.idle_requires_progress = true;
            result.progress_timeout = CODEX_FIRST_PROGRESS_TIMEOUT_SECONDS;
        }
        Ok(result)
    }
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

#[cfg(test)]
mod notice_tests {
    use super::*;
    #[test]
    fn phases_and_remaining_seconds() {
        for (phase, description) in [
            ("first_event", "62s waiting for the first provider event"),
            (
                "reconnect",
                "62s waiting for the first provider event after reconnect",
            ),
            (
                "pre_progress",
                "provider stream open; 62s without substantive model progress",
            ),
            (
                "post_event",
                "provider stream active; 62s without stream events",
            ),
            ("first_chunk", "62s waiting for the first stream chunk"),
            ("post_chunk", "stream open; 62s without stream output"),
        ] {
            assert_eq!(
                wait_notice_text("test", 62.8, phase, None),
                format!("⏳ waiting on test — {description}")
            );
            assert_eq!(wait_notice_text("test",62.8,phase,Some(("TTFB",-2.))),format!("⏳ still waiting on test — {description} (auto-reconnect: TTFB watchdog in 0s)"));
        }
    }
    #[test]
    fn only_phase_deadline_or_first_near_transition_rewrites() {
        let mut s = WaitNoticeState::default();
        assert!(s.should_emit("first_event", None));
        assert!(!s.should_emit("first_event", None));
        assert!(s.should_emit("reconnect", None));
        assert!(s.should_emit("reconnect", Some(("TTFB", 50.))));
        assert!(!s.should_emit("reconnect", Some(("TTFB", 15.01))));
        assert!(s.should_emit("reconnect", Some(("TTFB", 15.))));
        assert!(!s.should_emit("reconnect", Some(("TTFB", 5.))));
        assert!(s.should_emit("reconnect", Some(("wall-clock stale", 4.))));
        s.reset();
        assert!(s.should_emit("reconnect", Some(("wall-clock stale", 4.))));
    }
    #[test]
    fn earliest_enabled_deadline_uses_attempt_and_event_offsets() {
        let mut d = Deadlines::default();
        let mut c = Clock {
            call_start: 100.,
            retry_started: Some(125.),
            ..Clock::default()
        };
        assert_eq!(codex_watchdog_deadline(d, c, 0.), None);
        d.ttfb_timeout = Some(50.);
        d.stale_timeout = 75.;
        assert_eq!(
            codex_watchdog_deadline(d, c, 35.),
            Some(("wall-clock stale", 40.))
        );
        d.stale_timeout = 120.;
        assert_eq!(codex_watchdog_deadline(d, c, 35.), Some(("TTFB", 40.)));
        assert_eq!(codex_watchdog_deadline(d, c, 75.), None);
        c.last_event = Some(140.);
        d.idle_timeout = Some(15.);
        d.progress_timeout = 45.;
        assert_eq!(
            codex_watchdog_deadline(d, c, 43.),
            Some(("first progress", 27.))
        );
        d.progress_timeout = 0.;
        d.idle_requires_progress = true;
        assert_eq!(
            codex_watchdog_deadline(d, c, 43.),
            Some(("wall-clock stale", 77.))
        );
        c.last_progress = Some(139.);
        assert_eq!(
            codex_watchdog_deadline(d, c, 43.),
            Some(("stream idle", 12.))
        );
        d.idle_timeout = Some(f64::INFINITY);
        assert_eq!(
            codex_watchdog_deadline(d, c, 43.),
            Some(("wall-clock stale", 77.))
        );
    }
}
