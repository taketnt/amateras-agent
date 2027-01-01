//! Native restart watcher context. No inherited shell, Python path or credentials.
use super::{
    restart::is_supervised_gateway_launch, status::start_times_agree,
    status_pid_records::ProcessState,
};
use std::{
    collections::HashMap,
    path::{Component, Path, PathBuf},
    time::Duration,
};
pub const POLL_INTERVAL: Duration = Duration::from_millis(200);
pub struct WatcherEnv {
    pub profile_home: PathBuf,
    pub log_path: PathBuf,
}
pub fn watcher_environment(home: &Path, env: &HashMap<String, String>) -> Option<WatcherEnv> {
    if is_supervised_gateway_launch(env)
        || !home.is_absolute()
        || home.parent().is_none()
        || home.components().any(|c| matches!(c, Component::ParentDir))
    {
        return None;
    }
    Some(WatcherEnv {
        profile_home: home.to_owned(),
        log_path: home.join("logs").join("detached-restart.log"),
    })
}
#[derive(PartialEq, Eq, Debug)]
pub enum Wait {
    Poll(Duration),
    Ready,
    Deadline,
    Replaced,
    Unknown,
}
pub fn wait_for_parent(started: f64, observed: ProcessState, remaining: Duration) -> Wait {
    if !started.is_finite() || started <= 0.0 {
        return Wait::Unknown;
    }
    match observed {
        ProcessState::Absent => Wait::Ready,
        ProcessState::Running(t) if t.is_finite() && t > 0.0 => {
            if !start_times_agree(t, started) {
                Wait::Replaced
            } else if remaining.is_zero() {
                Wait::Deadline
            } else {
                Wait::Poll(POLL_INTERVAL.min(remaining))
            }
        }
        _ => Wait::Unknown,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    WatcherEnv {
        pythonpath ["PYTHONPATH"] => "",
    }
}

crate::native::inputs::assign! {
    WatcherEnv {
        set_pythonpath ["PYTHONPATH"],
    }
}
