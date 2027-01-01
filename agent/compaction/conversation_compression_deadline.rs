//! Live deadlines and suspend credit for local compression providers.
use super::{
    compression_lock_attestation::{deferred_session, with_deferred_session, DeferredSession},
    conversation_compression_fence::CompressionCommitFence,
};
use serde_json::Value;
use std::{
    cell::RefCell,
    net::IpAddr,
    sync::{Arc, Mutex, OnceLock},
    time::Instant,
};

pub const DEFAULT_CONTEXT_TIMEOUT_SECONDS: f64 = 120.0;
pub const DEFAULT_CONTEXT_TOTAL_CEILING_SECONDS: f64 = 600.0;
pub const AUX_COMPRESSION_TIMEOUT_FLOOR_SECONDS: f64 = 300.0;

fn number(v: &Value) -> Option<f64> {
    v.as_f64()
        .or_else(|| v.as_str()?.trim().parse().ok())
        .filter(|n| n.is_finite())
}

pub fn resolve_context_compression_timeouts(config: &Value) -> (f64, f64) {
    resolve_timeouts_with_aux(config, AUX_COMPRESSION_TIMEOUT_FLOOR_SECONDS)
}

/// Pass the compression section and the effective provider budget.
pub fn resolve_timeouts_with_aux(config: &Value, aux: f64) -> (f64, f64) {
    let mut idle =
        number(&config["context_timeout_seconds"]).unwrap_or(DEFAULT_CONTEXT_TIMEOUT_SECONDS);
    let mut total = number(&config["context_total_ceiling_seconds"])
        .filter(|n| *n > 0.)
        .unwrap_or(DEFAULT_CONTEXT_TOTAL_CEILING_SECONDS);
    if idle > 0. {
        if aux.is_finite() {
            idle = idle.max(aux)
        }
        total = total.max(idle);
    }
    (idle, total)
}

pub fn prior_timeout_failures(agent: &Value) -> i64 {
    agent["context_compressor"]["_consecutive_timeout_failures"]
        .as_i64()
        .unwrap_or(0)
}

pub fn request_exceeds_model_window(agent: &Value, request_tokens: &Value) -> Option<bool> {
    let window = agent["context_compressor"]["context_length"]
        .as_u64()
        .filter(|n| *n > 0)?;
    if let Some(n) = request_tokens.as_u64() {
        return Some(n > window);
    }
    request_tokens.as_i64().map(|_| false)
}

pub fn configured_output_reserve(agent: &Value) -> u64 {
    agent["max_tokens"].as_u64().unwrap_or(0)
}

pub fn request_fits_with_output_reserve(agent: &Value, request_tokens: &Value) -> bool {
    request_tokens
        .as_u64()
        .and_then(|n| n.checked_add(configured_output_reserve(agent)))
        .is_some_and(|total| {
            request_exceeds_model_window(agent, &Value::from(total)) == Some(false)
        })
}

pub fn resolve_context_compression_hard_ceiling(config: &Value) -> f64 {
    number(&config["context_hard_ceiling_seconds"])
        .unwrap_or_default()
        .max(0.)
}

pub fn effective_ceiling(fence: &CompressionCommitFence, ceiling: f64, wait_started: f64) -> f64 {
    fence
        .deadline_monotonic()
        .map_or(ceiling, |end| ceiling.max(end - wait_started))
}

pub type Seconds = Arc<dyn Fn() -> f64 + Send + Sync>;

pub fn monotonic_seconds() -> f64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_secs_f64()
}

#[derive(Clone, Default)]
struct Credit {
    saved: f64,
    sample: Option<Seconds>,
    start: f64,
}

#[derive(Clone)]
pub struct CompressionClock {
    pub monotonic: Seconds,
    state: Arc<Mutex<Credit>>,
}

impl CompressionClock {
    pub fn new(monotonic: Seconds) -> Self {
        Self {
            monotonic,
            state: Default::default(),
        }
    }

    pub fn credit(&self) -> f64 {
        let state = self.state.lock().unwrap().clone();
        let gap = state.sample.map_or(0., |read| read() - state.start);
        state.saved + if gap >= 0.1 { gap } else { 0. }
    }

    fn track<R>(&self, sample: Seconds, run: impl FnOnce() -> R) -> R {
        struct Tracking<'a>(&'a CompressionClock, Seconds);
        impl Drop for Tracking<'_> {
            fn drop(&mut self) {
                let saved = self.0.credit();
                let mut state = self.0.state.lock().unwrap();
                if state
                    .sample
                    .as_ref()
                    .is_some_and(|f| Arc::ptr_eq(f, &self.1))
                {
                    *state = Credit {
                        saved,
                        ..Default::default()
                    };
                }
            }
        }
        let next = Credit {
            saved: self.credit(),
            start: sample(),
            sample: Some(sample.clone()),
        };
        *self.state.lock().unwrap() = next;
        let _tracking = Tracking(self, sample);
        run()
    }

    pub fn local_call<R>(&self, awake: Seconds, run: impl FnOnce() -> R) -> R {
        let monotonic = self.monotonic.clone();
        self.track(Arc::new(move || monotonic() - awake()), run)
    }

    pub fn share_with_waiter<R>(&self, run: impl FnOnce() -> R) -> R {
        let Some(waiter) = bound_clock() else {
            return run();
        };
        if Arc::ptr_eq(&waiter.state, &self.state) {
            return run();
        }
        let source = self.clone();
        waiter.track(Arc::new(move || source.credit()), run)
    }

    pub fn bind<R>(&self, run: impl FnOnce() -> R) -> R {
        struct Restore(Option<CompressionClock>);
        impl Drop for Restore {
            fn drop(&mut self) {
                CLOCK.replace(self.0.take());
            }
        }
        let _restore = Restore(CLOCK.replace(Some(self.clone())));
        run()
    }
}

thread_local! {
    static CLOCK: RefCell<Option<CompressionClock>> = const { RefCell::new(None) };
    static FENCE: RefCell<Option<Arc<CompressionCommitFence>>> = const { RefCell::new(None) };
}

fn bound_clock() -> Option<CompressionClock> {
    CLOCK.with(|c| c.borrow().clone())
}

fn loopback(url: &str) -> bool {
    let raw = url.trim();
    let raw = raw
        .split_once("://")
        .map(|(_, v)| v)
        .unwrap_or_else(|| raw.strip_prefix("//").unwrap_or(raw));
    let authority = raw
        .split(['/', '?', '#'])
        .next()
        .unwrap_or_default()
        .rsplit('@')
        .next()
        .unwrap_or_default();
    let host = if let Some(rest) = authority.strip_prefix('[') {
        let Some((host, port)) = rest.split_once(']') else {
            return false;
        };
        if !port.is_empty() && !port.starts_with(':') {
            return false;
        }
        host
    } else if authority.matches(':').count() == 1 {
        authority.split_once(':').unwrap().0
    } else {
        authority
    };
    let host = host.trim_end_matches('.');
    host.eq_ignore_ascii_case("localhost")
        || host.parse::<IpAddr>().is_ok_and(|ip| match ip {
            IpAddr::V4(ip) => ip.is_loopback(),
            IpAddr::V6(ip) => {
                ip.is_loopback() || ip.to_ipv4_mapped().is_some_and(|v| v.is_loopback())
            }
        })
}

pub fn compression_call_clock<R>(
    base_url: &str,
    task: Option<&str>,
    monotonic: Seconds,
    awake: Seconds,
    run: impl FnOnce(Seconds) -> R,
) -> R {
    if task != Some("compression") || !loopback(base_url) {
        return run(monotonic);
    }
    let clock = bound_clock().unwrap_or_else(|| CompressionClock::new(monotonic));
    clock.local_call(awake.clone(), || run(awake))
}

pub fn current_fence() -> Option<Arc<CompressionCommitFence>> {
    FENCE.with(|slot| slot.borrow().clone())
}

pub fn aux_stream_deadline() -> Option<f64> {
    current_fence()?.deadline_monotonic()
}

pub fn prompt_reading_hook(seconds: f64) -> bool {
    current_fence().is_some_and(|f| f.extend_deadline(seconds))
}

/// Capture the provider worker's deadline, suspend-credit tracker and routing
/// snapshot together. Binding is local to this call even on reused threads.
#[derive(Clone)]
pub struct CompressionContext {
    fence: Option<Arc<CompressionCommitFence>>,
    clock: Option<CompressionClock>,
    session: Option<DeferredSession>,
}

impl CompressionContext {
    pub fn capture() -> Self {
        Self {
            fence: current_fence(),
            clock: bound_clock(),
            session: deferred_session(),
        }
    }

    pub fn run<R>(&self, run: impl FnOnce() -> R) -> R {
        struct Restore(
            Option<Arc<CompressionCommitFence>>,
            Option<CompressionClock>,
        );
        impl Drop for Restore {
            fn drop(&mut self) {
                CLOCK.replace(self.1.take());
                FENCE.replace(self.0.take());
            }
        }
        let _restore = Restore(
            FENCE.replace(self.fence.clone()),
            CLOCK.replace(self.clock.clone()),
        );
        with_deferred_session(self.session.clone(), run)
    }
}

/// Use CompressionContext::capture() to propagate the binding to a worker.
pub fn compression_deadline_scope<R>(
    fence: Option<Arc<CompressionCommitFence>>,
    run: impl FnOnce() -> R,
) -> R {
    struct Restore(Option<Arc<CompressionCommitFence>>);
    impl Drop for Restore {
        fn drop(&mut self) {
            FENCE.replace(self.0.take());
        }
    }
    let Some(fence) = fence else { return run() };
    let _restore = Restore(FENCE.replace(Some(fence.clone())));
    fence.clock.bind(run)
}

crate::hermes_cli::config::readers! {
    Cfg {
        context_timeout_seconds,
        context_total_ceiling_seconds,
        context_hard_ceiling_seconds,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Raw {
        compression => {},
    }
}

crate::native::inputs::required! {
    Cfg {
        context_timeout_seconds,
        context_total_ceiling_seconds,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cfg {
        context_hard_ceiling_seconds,
        context_timeout_seconds,
        context_total_ceiling_seconds,
    }
}

crate::native::inputs::checks! {
    Cfg {
        context_timeout_seconds_is_not_null ["context_timeout_seconds"] ne => null,
        context_total_ceiling_seconds_is_not_null ["context_total_ceiling_seconds"] ne => null,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::atomic::{AtomicU64, Ordering};

    #[test]
    fn timeout_floor_disable_and_hard_ceiling() {
        assert_eq!(
            resolve_context_compression_timeouts(&Value::Null),
            (300., 600.)
        );
        assert_eq!(
            resolve_context_compression_timeouts(
                &json!({"context_timeout_seconds":0,"context_total_ceiling_seconds":20})
            ),
            (0., 20.)
        );
        assert_eq!(resolve_timeouts_with_aux(&Value::Null, 700.), (700., 700.));
        for x in [json!(true), json!("inf"), json!(-1)] {
            assert_eq!(
                resolve_context_compression_hard_ceiling(
                    &json!({"context_hard_ceiling_seconds":x})
                ),
                0.
            );
        }
    }

    #[test]
    fn window_admission_requires_known_integers_without_overflow() {
        let agent = json!({"context_compressor":{"context_length":100},"max_tokens":10});
        assert!(request_fits_with_output_reserve(&agent, &json!(90)));
        for n in [
            json!(91),
            json!(false),
            json!(-1),
            json!(u64::MAX),
            Value::Null,
        ] {
            assert!(!request_fits_with_output_reserve(&agent, &n));
        }
        assert_eq!(request_exceeds_model_window(&Value::Null, &json!(1)), None);
    }

    #[test]
    fn only_local_compression_gets_credit() {
        let time = Arc::new(AtomicU64::new(1));
        let t = time.clone();
        let mono: Seconds = Arc::new(move || t.load(Ordering::Relaxed) as f64);
        let fence =
            Arc::new(CompressionCommitFence::with_monotonic(Some(10.), mono.clone()).unwrap());
        compression_deadline_scope(Some(fence.clone()), || {
            compression_call_clock(
                "http://[::ffff:127.0.0.1]:4000",
                Some("compression"),
                mono.clone(),
                Arc::new(|| 1.),
                |_| {
                    time.store(6, Ordering::Relaxed);
                    assert_eq!(aux_stream_deadline(), Some(16.));
                },
            );
            assert!(prompt_reading_hook(2.));
            assert_eq!(effective_ceiling(&fence, 10., 1.), 17.);
            assert!(!loopback("https://localhost@example.com"));
            assert_eq!(fence.seconds_since_progress(), 0.);
        });
        assert!(current_fence().is_none());
    }

    #[test]
    fn worker_receives_live_deadline_and_detached_session() {
        use super::super::compression_lock_attestation::active_deferred_holder;
        let fence =
            Arc::new(CompressionCommitFence::with_monotonic(Some(30.), Arc::new(|| 1.)).unwrap());
        let session = DeferredSession {
            session_id: "clock".into(),
            holder: "deadline".into(),
            active: Arc::new(|| true),
        };
        let context = compression_deadline_scope(Some(fence.clone()), || {
            with_deferred_session(Some(session), CompressionContext::capture)
        });
        std::thread::spawn(move || {
            assert!(current_fence().is_none());
            context.run(|| {
                assert_eq!(aux_stream_deadline(), Some(31.));
                assert!(prompt_reading_hook(4.));
                assert_eq!(active_deferred_holder("clock").as_deref(), Some("deadline"));
            });
            assert!(current_fence().is_none());
            assert!(deferred_session().is_none());
        })
        .join()
        .unwrap();
        assert_eq!(fence.deadline_monotonic(), Some(35.));
    }

    #[test]
    fn waiter_only_receives_credit_after_joining() {
        let ticks = Arc::new(AtomicU64::new(1));
        let shared = ticks.clone();
        let clock = CompressionClock::new(Arc::new(move || shared.load(Ordering::Relaxed) as f64));
        let waiter = CompressionClock::new(Arc::new(|| 1.));
        clock.local_call(Arc::new(|| 1.), || {
            ticks.store(5, Ordering::Relaxed);
            waiter.bind(|| {
                clock.share_with_waiter(|| {
                    assert_eq!(waiter.credit(), 0.);
                    ticks.store(8, Ordering::Relaxed);
                    assert_eq!(waiter.credit(), 3.);
                })
            });
            ticks.store(12, Ordering::Relaxed);
        });
        assert_eq!(clock.credit(), 11.);
        assert_eq!(waiter.credit(), 3.);
    }
}
