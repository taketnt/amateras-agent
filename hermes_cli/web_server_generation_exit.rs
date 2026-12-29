//! Dependency-generation retirement for a dashboard with an external supervisor.
use super::{web_server_idle_exit::IdleClientTracker, web_server_skew_exit::Watchdog};
use std::{
    io,
    path::{Path, PathBuf},
    sync::Arc,
    thread::JoinHandle,
    time::{Duration, Instant},
};

pub const COLLECT_INTERVAL_S: u64 = 3600;

pub trait GenerationHost: Send + Sync + 'static {
    /// A reason means this exact process pins a superseded generation.
    /// An unreadable generation returns Err and must never trigger collection.
    fn superseded_reason(&self, root: &Path) -> io::Result<Option<String>>;
    fn collect_unused(&self, root: &Path);
    fn chat_terminals(&self) -> Option<usize>;
    fn host_terminals(&self) -> Option<usize>;
    fn attached_sessions(&self) -> Option<usize>;
    /// Include pending process watchers as well as active processes.
    fn background_processes(&self) -> Option<usize>;
    fn pending_sign_ins(&self) -> Option<usize>;
    fn waiting_for(&self, reason: &str);
}

pub fn user_session_open(
    sockets: &IdleClientTracker,
    host: &dyn GenerationHost,
) -> Option<&'static str> {
    Some(if sockets.live_count() != 0 {
        "browser connection"
    } else if host.chat_terminals()? != 0 {
        "chat terminal"
    } else if host.host_terminals()? != 0 {
        "host terminal"
    } else if host.attached_sessions()? != 0 {
        "chat session"
    } else if host.background_processes()? != 0 {
        "background process"
    } else if host.pending_sign_ins()? != 0 {
        "MCP sign-in"
    } else {
        ""
    })
}

#[derive(Clone)]
pub struct GenerationObserver {
    root: PathBuf,
    host: Arc<dyn GenerationHost>,
    sockets: Arc<IdleClientTracker>,
    next_collect: Option<Instant>,
    held_by: Option<&'static str>,
}

impl GenerationObserver {
    pub fn new(
        root: PathBuf,
        host: Arc<dyn GenerationHost>,
        sockets: Arc<IdleClientTracker>,
    ) -> Self {
        Self {
            root,
            host,
            sockets,
            next_collect: None,
            held_by: None,
        }
    }

    pub fn observe(&mut self, now: Instant) -> Option<String> {
        let Some(reason) = self.host.superseded_reason(&self.root).ok()? else {
            if self.next_collect.is_none_or(|deadline| now >= deadline) {
                self.next_collect = Some(now + Duration::from_secs(COLLECT_INTERVAL_S));
                self.host.collect_unused(&self.root);
            }
            return None;
        };
        let held = user_session_open(&self.sockets, self.host.as_ref());
        if held != Some("") {
            if held != self.held_by {
                self.host
                    .waiting_for(held.unwrap_or("an unreadable session table"));
            }
            self.held_by = held;
            return None;
        }
        Some(format!("Dashboard: {reason}."))
    }

    /// Recheck under frozen admission. Reads must be fresh, even after two positive polls.
    pub fn confirm(&self) -> bool {
        matches!(self.host.superseded_reason(&self.root), Ok(Some(_)))
            && user_session_open(&self.sockets, self.host.as_ref()) == Some("")
    }
}

pub fn start_generation_watchdog(
    watchdog: Watchdog,
    mut observer: GenerationObserver,
    external_supervisor: bool,
) -> io::Result<Option<JoinHandle<()>>> {
    if !external_supervisor {
        return Ok(None);
    }
    let confirmation = observer.clone();
    watchdog
        .start(
            "dependency-generation-watchdog",
            move || observer.observe(Instant::now()),
            move || confirmation.confirm(),
        )
        .map(Some)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    #[derive(Default)]
    struct Host {
        stale: AtomicBool,
        collections: AtomicUsize,
    }

    impl GenerationHost for Host {
        fn superseded_reason(&self, _: &Path) -> io::Result<Option<String>> {
            Ok(self
                .stale
                .load(Ordering::Relaxed)
                .then(|| "replaced".into()))
        }
        fn collect_unused(&self, _: &Path) {
            self.collections.fetch_add(1, Ordering::Relaxed);
        }
        fn chat_terminals(&self) -> Option<usize> {
            Some(0)
        }
        fn host_terminals(&self) -> Option<usize> {
            Some(0)
        }
        fn attached_sessions(&self) -> Option<usize> {
            Some(0)
        }
        fn background_processes(&self) -> Option<usize> {
            Some(0)
        }
        fn pending_sign_ins(&self) -> Option<usize> {
            Some(0)
        }
        fn waiting_for(&self, _: &str) {}
    }

    #[test]
    fn collect_hourly_and_recheck_connections_before_commit() {
        let sockets = Arc::new(IdleClientTracker::default());
        let host = Arc::new(Host::default());
        let mut obs = GenerationObserver::new("test".into(), host.clone(), sockets.clone());
        let start = Instant::now();
        for seconds in [0, 3599, 3600] {
            assert!(obs.observe(start + Duration::from_secs(seconds)).is_none());
        }
        assert_eq!(host.collections.load(Ordering::Relaxed), 2);
        host.stale.store(true, Ordering::Relaxed);
        assert!(obs.observe(start).is_some());
        sockets.on_open();
        assert!(!obs.confirm());
        sockets.on_close();
        assert!(obs.confirm());
        host.stale.store(false, Ordering::Relaxed);
        assert!(!obs.confirm());
    }
}
