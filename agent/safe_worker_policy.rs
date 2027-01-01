//! Bind once before initializing the worker runtime. No environment switch can grant a policy.
use serde_json::Value;
use std::sync::Mutex;
struct Snapshot {
    pid: u32,
    safe_mode: bool,
    ignore_user_config: bool,
    config: Value,
}
#[derive(Default)]
struct State {
    bound: Option<Snapshot>,
    started: bool,
}
static POLICY: Mutex<State> = Mutex::new(State {
    bound: None,
    started: false,
});
fn check(state: &State) -> Result<(), &'static str> {
    if state
        .bound
        .as_ref()
        .is_some_and(|s| s.pid != std::process::id())
    {
        return Err("worker policy cannot cross fork");
    }
    Ok(())
}
pub(crate) fn bind(
    config: &Value,
    safe_mode: bool,
    ignore_user_config: bool,
) -> Result<(), &'static str> {
    if !config.is_object() || (safe_mode && !ignore_user_config) {
        return Err("invalid worker policy");
    }
    let mut state = POLICY.lock().map_err(|_| "worker policy unavailable")?;
    check(&state)?;
    if state.bound.is_some() || state.started {
        return Err("worker policy already bound or runtime started");
    }
    state.bound = Some(Snapshot {
        pid: std::process::id(),
        safe_mode,
        ignore_user_config,
        config: config.clone(),
    });
    Ok(())
}
pub fn begin_runtime() -> Result<(), &'static str> {
    let mut state = POLICY.lock().map_err(|_| "worker policy unavailable")?;
    check(&state)?;
    state.started = true;
    Ok(())
}
fn read<T>(f: impl FnOnce(Option<&Snapshot>) -> T) -> Result<T, &'static str> {
    let state = POLICY.lock().map_err(|_| "worker policy unavailable")?;
    check(&state)?;
    Ok(f(state.bound.as_ref()))
}
pub fn safe_worker_enabled() -> Result<bool, &'static str> {
    read(|s| s.is_some_and(|p| p.safe_mode))
}
pub fn ignore_user_config() -> Result<bool, &'static str> {
    read(|s| s.is_some_and(|p| p.ignore_user_config))
}
pub fn worker_config_snapshot() -> Result<Option<Value>, &'static str> {
    read(|s| s.map(|p| p.config.clone()))
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    pub struct SafeWorkerPolicy {
        pid: i64,
        safe_mode: bool,
        ignore_user_config: bool,
        config_json: String,
    }
}
