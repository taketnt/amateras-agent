use super::{
    plugin_validate::ValidationReport,
    plugins_install_scan::{should_allow_plugin_install, ScanResult},
    plugins_load_guard::LoadGuard,
};
use serde_json::Value;
use std::{
    sync::{
        atomic::{AtomicUsize, Ordering},
        mpsc, Arc,
    },
    time::Duration,
};

pub fn load_timeout(config: &Value) -> Duration {
    let raw = &config["plugins"]["load_timeout_seconds"];
    let secs = raw
        .as_f64()
        .or_else(|| raw.as_str()?.trim().parse().ok())
        .filter(|n| n.is_finite() && *n >= 0.0)
        .unwrap_or(10.0);
    Duration::from_secs_f64(secs.min(600.0))
}

pub fn verify_snapshot(
    report: &ValidationReport,
    scan: &ScanResult,
    fingerprint: [u8; 32],
) -> Result<(), String> {
    if !report.ok()
        || report.checks.is_empty()
        || should_allow_plugin_install(scan, false) != Some(true)
        || scan.fingerprint() != fingerprint
    {
        return Err("plugin snapshot not cleared for activation".into());
    }
    Ok(())
}

static IN_FLIGHT: AtomicUsize = AtomicUsize::new(0);
struct Slot;
impl Drop for Slot {
    fn drop(&mut self) {
        IN_FLIGHT.fetch_sub(1, Ordering::AcqRel);
    }
}

/// Workers only prepare return values. Commit after the deadline check on the
/// caller's thread. A late result is dropped, never published into a live registry.
pub fn run_with_load_deadline<T: Send + 'static>(
    timeout: Duration,
    prepare: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    if timeout.is_zero() {
        return prepare();
    }
    IN_FLIGHT
        .fetch_update(Ordering::AcqRel, Ordering::Acquire, |n| {
            (n < 8).then_some(n + 1)
        })
        .map_err(|_| "plugin loader capacity exhausted")?;
    let slot = Slot;
    let (tx, rx) = mpsc::sync_channel(1);
    let guard = Arc::new(LoadGuard::default());
    let worker = Arc::clone(&guard);
    std::thread::Builder::new()
        .name("plugin-load".into())
        .spawn(move || {
            let _slot = slot;
            let result = prepare();
            let _ = worker.register("register_batch", || tx.send(result));
        })
        .map_err(|e| e.to_string())?;
    match rx.recv_timeout(timeout) {
        Ok(result) => result,
        Err(e) => {
            guard.abandon_load(|| {});
            Err(format!("plugin loader failed: {e}"))
        }
    }
}

#[test]
fn invalid_deadline_uses_default_and_zero_runs_inline() {
    use serde_json::json;
    assert_eq!(
        load_timeout(&json!({"plugins":{"load_timeout_seconds":-1}})),
        Duration::from_secs(10)
    );
    assert_eq!(
        load_timeout(&json!({"plugins":{"load_timeout_seconds":"700"}})),
        Duration::from_secs(600)
    );
    assert_eq!(run_with_load_deadline(Duration::ZERO, || Ok(7)), Ok(7));
}

crate::hermes_cli::config::readers! {
    PluginsCfg {
        load_timeout_seconds,
    }
}

crate::native::failure::named! {
    PluginLoadTimeout: ["Exception"],
    PluginHomeMoved: ["RuntimeError", "Exception"],
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        config,
        settings,
    }
}

pub const LOAD_TIMEOUT_SECS: f64 = 10.0;
pub const MAX_LOAD_TIMEOUT_SECS: f64 = 600.0;
pub const MAX_ABANDONED_LOADERS: usize = 8;

crate::native::inputs::required! {
    PluginsCfg {
        load_timeout_seconds,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    PluginsCfg {
        load_timeout_seconds,
    }
}

crate::native::inputs::checks! {
    PluginsCfg {
        load_timeout_seconds_is_null ["load_timeout_seconds"] eq => null,
    }
}
