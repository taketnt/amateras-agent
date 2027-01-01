//! Detached native gateway restart planning. The executable must be verified again at handoff.
use super::{
    restart_watcher_env::{wait_for_parent, watcher_environment, Wait, WatcherEnv},
    status::{pid_from_record, start_time},
    status_pid_records::ProcessState,
};
use serde_json::Value;
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    time::Duration,
};
pub struct DetachedRestart {
    pub executable: PathBuf,
    pub arguments: [&'static str; 2],
    pub windows: bool,
    pub parent_pid: u32,
    pub context: WatcherEnv,
    parent_start: f64,
    delay: Duration,
    complete: bool,
}
pub struct LaunchContext<'a> {
    pub home: &'a Path,
    pub executable: &'a Path,
    pub environment: &'a HashMap<String, String>,
    pub parent_record: &'a Value,
    pub restart_after_s: f64,
}
/// The host resolves a moved installation and checks the native binary's provenance.
pub fn plan_detached_restart(
    context: &LaunchContext<'_>,
    windows: bool,
    resolve_verified: impl FnOnce(&Path) -> Option<PathBuf>,
) -> Option<DetachedRestart> {
    let watcher = watcher_environment(context.home, context.environment)?;
    let delay = Duration::try_from_secs_f64(context.restart_after_s).ok()?;
    let parent_pid = pid_from_record(context.parent_record)?;
    let parent_start = start_time(context.parent_record)?;
    let executable = resolve_verified(context.executable)?;
    if !executable.is_absolute() || executable.file_name().is_none() {
        return None;
    }
    Some(DetachedRestart {
        executable,
        arguments: ["gateway", "restart"],
        windows,
        parent_pid,
        context: watcher,
        parent_start,
        delay,
        complete: false,
    })
}
pub fn windows_restart_plan(
    context: &LaunchContext<'_>,
    resolve_verified: impl FnOnce(&Path) -> Option<PathBuf>,
) -> Option<DetachedRestart> {
    plan_detached_restart(context, true, resolve_verified)
}
impl DetachedRestart {
    /// A deadline requires an explicit takeover decision. No second launch on repeated polls.
    pub fn poll(
        &mut self,
        elapsed: Duration,
        probe: impl FnOnce(u32) -> ProcessState,
    ) -> Option<Wait> {
        if self.complete {
            return None;
        }
        let state = wait_for_parent(
            self.parent_start,
            probe(self.parent_pid),
            self.delay.saturating_sub(elapsed),
        );
        if !matches!(state, Wait::Poll(_)) {
            self.complete = true;
        }
        Some(state)
    }
}
pub fn restart_abort_message() -> &'static str {
    "Amateras could not verify a working executable. The gateway is still serving. Check the installation before retrying amateras gateway restart."
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new("VIRTUAL_ENV", InputType::Text, None)]
};

crate::native::inputs::fields! {
    @module option_inputs;
    WatcherEnv {
        virtual_env ["VIRTUAL_ENV"],
    }
}

crate::native::inputs::assign! {
    WatcherEnv {
        set_virtual_env ["VIRTUAL_ENV"],
    }
}

crate::native::inputs::checks! {
    WatcherEnv {
        has_virtual_env ["VIRTUAL_ENV"] truthy,
    }
}
