use super::{run_runtime_init::Lifecycle, run_shutdown::resolve_gateway_exit_verdict};
use serde_json::Value;
use std::{fs, path::Path};
/// Match one process incarnation and the current marker. A rollback withdraws the pause.
pub fn current_store_pause(params: &Value, started: f64, marker: &Path) -> bool {
    if params["pid"].as_u64() != Some(u64::from(std::process::id()))
        || params["started"].as_f64() != Some(started)
    {
        return false;
    }
    let Some(expected) = params["store_pause"].as_str() else {
        return false;
    };
    fs::read(marker).is_ok_and(|bytes| bytes.into_iter().map(char::from).eq(expected.chars()))
}
pub fn start_gateway_run_runner(
    state: &Lifecycle,
    success: bool,
    shutdown_mcp: impl FnOnce(),
    shutdown_health: impl FnOnce(),
) -> Result<Option<bool>, i32> {
    if !success {
        shutdown_health();
        return Ok(Some(false));
    }
    if state.clean_exit {
        shutdown_health();
        return state.exit_code.map_or(Ok(Some(true)), Err);
    }
    if !state.running {
        shutdown_mcp();
        shutdown_health();
        return resolve_gateway_exit_verdict(
            state.shutdown,
            state.failure,
            state.exit_code,
            state.shutdown.signal,
        )
        .map(Some);
    }
    Ok(None)
}
