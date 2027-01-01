//! Cooperative retirement of a backend whose loaded code is stale.
use super::{
    backend_retirement::{RetirementFence, RETIREMENT},
    web_server_idle_loop::IdleServer,
    web_server_idle_proof::{idle_proof, pending_human_input},
};
use crate::gateway::code_skew::CodeSkew;
use serde_json::Value;
use std::{
    io,
    sync::Arc,
    thread::{self, JoinHandle},
    time::Duration,
};

pub const DEFAULT_SKEW_POLL_S: u64 = 30;

pub trait RetirementHost: Send + Sync + 'static {
    fn busy_ledger(&self) -> Value;
    fn open_requests(&self) -> Option<usize>;
    fn pending_approvals(&self) -> Option<usize>;
    /// Return fresh OS cryptographic random bytes or None on failure.
    fn random(&self) -> Option<[u8; 32]>;
    fn retired(&self, reason: &str);
}

pub fn should_retire_for_skew(skew: Option<(&str, &str)>, updating: Option<bool>) -> bool {
    updating == Some(false)
        && skew.is_some_and(|(boot, disk)| {
            !boot.is_empty() && !disk.is_empty() && boot != "unresolved" && disk != "unresolved"
        })
}

pub struct Watchdog {
    pub server: Arc<IdleServer>,
    pub host: Arc<dyn RetirementHost>,
    pub poll: Duration,
    pub max_polls: Option<usize>,
}

impl Watchdog {
    pub fn new(server: Arc<IdleServer>, host: Arc<dyn RetirementHost>, seconds: u64) -> Self {
        Self {
            server,
            host,
            poll: Duration::from_secs(seconds),
            max_polls: None,
        }
    }

    fn run(
        self,
        fence: &RetirementFence,
        mut observe: impl FnMut() -> Option<String>,
        mut confirm: impl FnMut() -> bool,
    ) {
        let mut seen = 0usize;
        let mut polls = 0usize;
        let host = self.host.as_ref();
        while !self.server.should_exit() && self.max_polls.is_none_or(|limit| polls < limit) {
            polls += 1;
            if let Some(reason) = observe().filter(|s| !s.is_empty()) {
                seen = seen.saturating_add(1);
                if seen >= 2 {
                    let permit = fence.prepare(
                        || {
                            idle_proof(
                                || host.busy_ledger(),
                                || {
                                    pending_human_input(
                                        || host.open_requests(),
                                        || host.pending_approvals(),
                                    )
                                },
                            )["idle"]
                                .as_bool()
                        },
                        || host.random(),
                    );
                    if let Some(token) = permit["token"].as_str().filter(|_| permit["ok"] == true) {
                        if !confirm() {
                            fence.cancel(token);
                        } else if fence.commit(token)["ok"] == true {
                            self.server.set_should_exit(true);
                            host.retired(&reason);
                            return;
                        }
                    }
                }
            } else {
                seen = 0;
            }
            if self.max_polls == Some(polls) || self.server.wait_for_exit(self.poll) {
                return;
            }
        }
    }

    pub fn start(
        self,
        name: &str,
        observe: impl FnMut() -> Option<String> + Send + 'static,
        confirm: impl FnMut() -> bool + Send + 'static,
    ) -> io::Result<JoinHandle<()>> {
        thread::Builder::new().name(name.to_owned()).spawn(move || {
            self.run(&RETIREMENT, observe, confirm);
        })
    }
}

pub fn start_code_skew_watchdog(
    watchdog: Watchdog,
    boot: CodeSkew,
    mut disk_fingerprint: impl FnMut() -> Option<String> + Send + 'static,
    mut updating: impl FnMut() -> Option<bool> + Send + 'static,
) -> io::Result<JoinHandle<()>> {
    watchdog.start(
        "ssh-isolated-skew-watchdog",
        move || {
            let (before, after) = boot.detect_code_skew(disk_fingerprint().as_deref())?;
            should_retire_for_skew(Some((&before, &after)), updating()).then(|| {
                format!("Loaded revision {before} replaced by {after}. Retiring the idle backend.")
            })
        },
        || true,
    )
}

crate::native::inputs::fields! {
    @module option_inputs;
    Permit {
        ok,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Host;
    impl RetirementHost for Host {
        fn busy_ledger(&self) -> Value {
            Value::Bool(false)
        }
        fn open_requests(&self) -> Option<usize> {
            Some(0)
        }
        fn pending_approvals(&self) -> Option<usize> {
            Some(0)
        }
        fn random(&self) -> Option<[u8; 32]> {
            Some([1; 32])
        }
        fn retired(&self, _: &str) {}
    }

    #[test]
    fn requires_consecutive_observations_and_reopens_on_failed_confirmation() {
        let fence = RetirementFence::default();
        let server = Arc::new(IdleServer::default());
        let run = |observations: &[bool], confirmed: bool| {
            let mut watchdog = Watchdog::new(server.clone(), Arc::new(Host), 0);
            watchdog.max_polls = Some(observations.len());
            let mut readings = observations.iter();
            watchdog.run(
                &fence,
                || readings.next().copied().unwrap().then(|| "stale".into()),
                || {
                    assert!(fence.acquire().is_none());
                    confirmed
                },
            );
        };
        run(&[true, false, true], true);
        assert!(!server.should_exit());
        run(&[true, true], false);
        assert!(fence.acquire().is_some());
        run(&[true, true], true);
        assert!(server.should_exit());
        assert!(fence.acquire().is_none());
        assert!(!should_retire_for_skew(Some(("old", "new")), None));
    }
}
