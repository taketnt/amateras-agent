//! A per-attempt no-progress timer. The host supplies an attempt-scoped cancellation handle.
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

pub type Windows = (Duration, Option<Duration>);

pub fn chat_stream_windows(
    default: Duration,
    task_window: Option<Duration>,
    cloud_stale: Option<Duration>,
    timeout: Option<Duration>,
) -> Windows {
    let window = task_window.filter(|d| !d.is_zero()).unwrap_or(default);
    let cap = timeout.filter(|d| !d.is_zero()).unwrap_or(Duration::MAX);
    (window.min(cap), cloud_stale.map(|d| d.max(window).min(cap)))
}

struct State {
    deadline: Option<Instant>,
    done: bool,
    fired: bool,
    saw_progress: bool,
}

pub struct ChatStreamWatchdog {
    shared: Arc<(Mutex<State>, Condvar)>,
    timer: Option<JoinHandle<()>>,
    windows: Windows,
    started: Instant,
}

impl ChatStreamWatchdog {
    /// Cancel must only wake this attempt's reader. Finish before returning a connection to its pool.
    pub fn new(windows: Windows, cancel: impl FnOnce() + Send + 'static) -> std::io::Result<Self> {
        let started = Instant::now();
        let shared = Arc::new((
            Mutex::new(State {
                deadline: windows.1.and_then(|w| started.checked_add(w)),
                done: false,
                fired: false,
                saw_progress: false,
            }),
            Condvar::new(),
        ));
        let worker = Arc::clone(&shared);
        let timer = thread::Builder::new()
            .name("aux-watchdog".into())
            .spawn(move || {
                let (mutex, wake) = &*worker;
                let mut state = mutex.lock().unwrap_or_else(|p| p.into_inner());
                while !state.done {
                    if let Some(deadline) = state.deadline {
                        let remaining = deadline.saturating_duration_since(Instant::now());
                        if remaining.is_zero() {
                            state.fired = true;
                            drop(state);
                            cancel();
                            break;
                        }
                        state = wake
                            .wait_timeout(state, remaining)
                            .unwrap_or_else(|p| p.into_inner())
                            .0;
                    } else {
                        state = wake.wait(state).unwrap_or_else(|p| p.into_inner());
                    }
                }
            })?;
        Ok(Self {
            shared,
            timer: Some(timer),
            windows,
            started,
        })
    }
    pub fn progress(&self) {
        let mut state = self.shared.0.lock().unwrap_or_else(|p| p.into_inner());
        if !state.done && !state.fired {
            state.saw_progress = true;
            state.deadline = Instant::now().checked_add(self.windows.0);
            self.shared.1.notify_one();
        }
    }
    pub fn finish(&mut self) {
        self.shared.0.lock().unwrap_or_else(|p| p.into_inner()).done = true;
        self.shared.1.notify_one();
        if let Some(timer) = self.timer.take() {
            let _ = timer.join();
        }
    }
    pub fn timeout_error(&self) -> Option<String> {
        let state = self.shared.0.lock().unwrap_or_else(|p| p.into_inner());
        if !state.fired {
            return None;
        }
        let elapsed = self.started.elapsed().as_secs_f64();
        Some(if state.saw_progress {
            format!("Auxiliary chat stream stalled: no new output for {:.1}s ({elapsed:.1}s elapsed, timed out)",self.windows.0.as_secs_f64())
        } else {
            format!("Auxiliary chat stream produced no output within {:.1}s (no-progress timeout, {elapsed:.1}s elapsed)",self.windows.1.unwrap_or_default().as_secs_f64())
        })
    }
}
impl Drop for ChatStreamWatchdog {
    fn drop(&mut self) {
        self.finish();
    }
}

pub fn consume_chat_stream<T>(
    chunks: &mut impl Iterator<Item = Result<T, String>>,
    mut feed: impl FnMut(T) -> Result<(bool, bool), String>,
    mut watchdog: Option<ChatStreamWatchdog>,
) -> Result<(), String> {
    let mut finished = false;
    let result = chunks.try_for_each(|chunk| {
        let (progress, terminal) = feed(chunk?)?;
        finished |= terminal;
        if let Some(timer) = &watchdog {
            if progress {
                timer.progress();
            }
        }
        Ok::<(), String>(())
    });
    if let Some(timer) = &mut watchdog {
        timer.finish();
        if let Some(err) = timer.timeout_error() {
            return if finished { Ok(()) } else { Err(err) };
        }
    }
    result
}

crate::native::inputs::fields! {
    Kwargs {
        model,
        timeout,
    }
}
