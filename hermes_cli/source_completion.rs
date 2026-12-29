//! Finalize a prepared Rust source checkout under an explicit local install lock.
//! Nothing here invokes package managers, contacts a service or schedules an update.
use super::source_stamp::{write_source_stamp, Checkout};
use std::{path::Path, time::Duration};

pub const INSTALLER_LOCK_WAIT_SECONDS: u64 = 30 * 60;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Launchers,
    Build,
    Maintenance,
}

#[derive(Default)]
pub struct Options {
    pub desktop: bool,
    pub assume_yes: bool,
    pub gateway_mode: bool,
    pub pre_update_snapshot_id: Option<String>,
    pub pre_update_version: Option<String>,
    pub completion_message: Option<String>,
    pub announce: Option<String>,
    pub lock_wait: Duration,
}

#[derive(Default, Debug, PartialEq, Eq)]
pub struct Outcome {
    pub completed: bool,
    pub owed: Vec<Step>,
    pub stamp_written: bool,
}

/// All steps run locally on material already supplied by the operator.
/// A guard releases the update lock on drop, including early returns.
pub trait CompletionHost: Checkout {
    type Guard;
    fn authorized(&self, root: &Path, options: &Options) -> bool;
    fn acquire(&self, root: &Path) -> Result<Option<Self::Guard>, &'static str>;
    fn monotonic(&self) -> Duration;
    fn wait(&self, delay: Duration);
    fn waiting_notice(&self) {}
    fn announce(&self, _text: &str) {}
    fn record_followup(&self, step: Step);
    fn publish_launchers(&self, root: &Path) -> Result<(), &'static str>;
    fn build_products(&self, root: &Path, desktop: bool) -> Result<(), &'static str>;
    fn maintain(&self, root: &Path, options: &Options, owed: &[Step])
        -> Result<bool, &'static str>;
}

fn acquire_waiting<H: CompletionHost>(
    host: &H,
    root: &Path,
    wait: Duration,
) -> Result<H::Guard, &'static str> {
    let deadline = host.monotonic().saturating_add(wait);
    let mut next_notice = Duration::ZERO;
    loop {
        if let Some(guard) = host.acquire(root)? {
            return Ok(guard);
        }
        let now = host.monotonic();
        if now >= deadline {
            return Err("another source update is still running");
        }
        if now >= next_notice {
            host.waiting_notice();
            next_notice = now.saturating_add(Duration::from_secs(60));
        }
        host.wait((deadline - now).min(Duration::from_secs(2)));
    }
}

fn complete_locked(root: &Path, host: &impl CompletionHost, options: &Options) -> Outcome {
    let mut owed = Vec::new();
    if host.publish_launchers(root).is_err() {
        host.record_followup(Step::Launchers);
        owed.push(Step::Launchers);
    }
    if host.build_products(root, options.desktop).is_err() {
        host.record_followup(Step::Build);
        owed.push(Step::Build);
    }
    if let Some(message) = options.announce.as_deref().filter(|s| !s.is_empty()) {
        host.announce(message);
    }
    let verdict = host.maintain(root, options, &owed).unwrap_or_else(|_| {
        host.record_followup(Step::Maintenance);
        owed.push(Step::Maintenance);
        false
    });
    let stamp_written =
        owed.is_empty() && matches!(write_source_stamp(root, false, host), Ok(Some(_)));
    Outcome {
        completed: owed.is_empty() && verdict,
        owed,
        stamp_written,
    }
}

pub fn complete_source_checkout(
    root: &Path,
    host: &impl CompletionHost,
    options: &Options,
) -> Result<Outcome, &'static str> {
    let root = root
        .canonicalize()
        .map_err(|_| "source checkout unavailable")?;
    if !root
        .join("hermes_cli/source_completion.rs")
        .symlink_metadata()
        .is_ok_and(|m| m.is_file())
        || !root.join("Cargo.toml").is_file()
    {
        return Err("not an Amateras source checkout");
    }
    if !host.authorized(&root, options) {
        return Err("source completion not authorized");
    }
    let _guard = acquire_waiting(host, &root, options.lock_wait)?;
    Ok(complete_locked(&root, host, options))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::Cell, io};

    #[derive(Default)]
    struct Mock(Cell<Duration>);
    impl Checkout for Mock {
        fn git_version_info(&self, _: &Path) -> io::Result<serde_json::Value> {
            panic!("no stamp after failed build")
        }
        fn reset_version_cache(&self) {}
        fn utc_iso(&self) -> String {
            String::new()
        }
        fn utc_millis_z(&self) -> String {
            String::new()
        }
    }
    impl CompletionHost for Mock {
        type Guard = ();
        fn authorized(&self, _: &Path, _: &Options) -> bool {
            false
        }
        fn acquire(&self, _: &Path) -> Result<Option<()>, &'static str> {
            Ok(None)
        }
        fn monotonic(&self) -> Duration {
            self.0.get()
        }
        fn wait(&self, d: Duration) {
            self.0.set(self.0.get() + d);
        }
        fn record_followup(&self, step: Step) {
            assert_eq!(step, Step::Build);
        }
        fn publish_launchers(&self, _: &Path) -> Result<(), &'static str> {
            Ok(())
        }
        fn build_products(&self, _: &Path, _: bool) -> Result<(), &'static str> {
            Err("offline")
        }
        fn maintain(&self, _: &Path, _: &Options, owed: &[Step]) -> Result<bool, &'static str> {
            assert_eq!(owed, &[Step::Build]);
            Ok(true)
        }
    }

    #[test]
    fn wait_is_bounded() {
        let host = Mock::default();
        assert!(acquire_waiting(&host, Path::new("."), Duration::from_secs(3)).is_err());
        assert_eq!(host.monotonic(), Duration::from_secs(3));
    }

    #[test]
    fn failed_work_prevents_stamp() {
        let result = complete_locked(Path::new("."), &Mock::default(), &Options::default());
        assert_eq!(result.owed, [Step::Build]);
        assert!(!result.completed && !result.stamp_written);
    }
}
