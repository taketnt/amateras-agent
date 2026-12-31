//! Best-effort marker for a deliberate systemd service stop.
use std::path::Path;
pub fn resolve_target_pid(argv: &[String], mainpid: Option<&str>) -> Option<u32> {
    argv.get(1)
        .map(String::as_str)
        .filter(|v| !v.is_empty())
        .or(mainpid)?
        .trim()
        .parse::<u32>()
        .ok()
        .filter(|pid| *pid > 0)
}
pub fn main(
    home: &Path,
    argv: &[String],
    started: impl FnOnce(u32) -> Option<u64>,
    now: f64,
) -> i32 {
    if let Some(pid) = resolve_target_pid(argv, std::env::var("MAINPID").ok().as_deref()) {
        let _ = super::status::write_planned_stop_marker(home, pid, started(pid), now);
    }
    0
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new("MAINPID", InputType::Integer, None)]
};
