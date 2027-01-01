//! Desktop status and lifecycle gates. The host owns any process, locks and display.
use super::{
    lease::Lease,
    placement::{Placement, GATEWAY, TERMINAL},
    resources::{memory_blocker, min_free_mb, MemoryInfo},
};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
pub const DEFAULT_IDLE_STOP_MINUTES: u64 = 30;
pub const REQUIRED_BINARIES: [&str; 10] = [
    "Xvnc",
    "xfwm4",
    "xfce4-panel",
    "xfdesktop",
    "xfsettingsd",
    "dbus-run-session",
    "xauth",
    "xdpyinfo",
    "setxkbmap",
    "xprop",
];
pub fn state_dir(home: &Path) -> PathBuf {
    home.join("bot-desktop")
}
pub fn is_supported_host() -> bool {
    cfg!(target_os = "linux")
}
pub fn missing_binaries(found: impl Fn(&str) -> bool) -> Vec<&'static str> {
    REQUIRED_BINARIES
        .into_iter()
        .filter(|name| !found(name))
        .collect()
}
pub fn pick_display(recorded: Option<u16>, busy: impl Fn(u16) -> bool) -> Option<u16> {
    recorded
        .filter(|&n| !busy(n))
        .or_else(|| (20..=89).find(|&n| !busy(n)))
}
pub fn geometry(cfg: &Value) -> &str {
    cfg["bot_desktop"]["geometry"]
        .as_str()
        .filter(|s| {
            s.split_once('x')
                .is_some_and(|(w, h)| [w, h].iter().all(|n| n.parse::<u16>().is_ok_and(|n| n > 0)))
        })
        .unwrap_or("1440x900")
}
pub fn idle_stop_seconds(cfg: &Value) -> f64 {
    let raw = &cfg["bot_desktop"]["idle_stop_minutes"];
    let seconds = 60.
        * raw
            .as_f64()
            .or_else(|| raw.as_str()?.trim().parse().ok())
            .unwrap_or(DEFAULT_IDLE_STOP_MINUTES as f64);
    if seconds.is_finite() && seconds > 0. {
        seconds
    } else {
        0.
    }
}
pub fn idle_seconds(now: f64, activity: Option<f64>, published: Option<f64>) -> Option<f64> {
    let elapsed = now - activity.or(published)?;
    elapsed.is_finite().then_some(elapsed.max(0.))
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Launcher {
    pub pid: u32,
    pub born: f64,
}
impl Launcher {
    pub fn same_process(self, other: Self) -> bool {
        self.pid > 0
            && self.pid == other.pid
            && self.born >= 0.
            && other.born >= 0.
            && (self.born - other.born).abs() < 0.01
    }
}
pub fn idle_due(
    limit: f64,
    idle: Option<f64>,
    human: bool,
    current: Option<Launcher>,
    expected: Option<Launcher>,
) -> bool {
    let Some(current) = current else {
        return false;
    };
    if !current.same_process(expected.unwrap_or(current)) || !limit.is_finite() || limit <= 0. {
        return false;
    }
    let threshold = if human { (4. * limit).max(600.) } else { limit };
    idle.is_some_and(|s| s.is_finite() && s >= threshold)
}
pub struct DesktopStatus {
    pub profile: String,
    pub placement: Placement,
    pub memory: MemoryInfo,
    pub missing: Vec<String>,
    pub launcher: Option<Launcher>,
    pub display: Option<u16>,
    pub idle: Option<f64>,
}
impl DesktopStatus {
    pub fn supported(&self) -> bool {
        self.placement.location == TERMINAL
            || (self.placement.location == GATEWAY && is_supported_host())
    }
    pub fn status(&self, cfg: &Value) -> Value {
        json!({"profile":self.profile,"placement":self.placement.location,"backend":self.placement.backend,
            "supported":self.supported(),"installed":self.missing.is_empty(),"missing":self.missing,
            "running":self.launcher.is_some(),"pid":self.launcher.map(|l|l.pid),"display":self.display.map(|n|format!(":{n}")),
            "geometry":geometry(cfg),"memory_available_mb":self.memory.available_mb,"memory_limit_mb":self.memory.limit_mb,
            "blocker":memory_blocker(self.memory,min_free_mb(cfg))})
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    Start,
    Stop(Launcher),
    StopIdle(Launcher),
    OpenViewer(Launcher),
    AgentInput(Launcher),
}
/// Called within the owner's profile lock. The host rechecks the lease epoch
/// and launcher identity before committing the authorized operation.
pub fn operate<T>(
    state: &DesktopStatus,
    cfg: &Value,
    lease: &Lease,
    action: Action,
    approve: impl FnOnce(&DesktopStatus, i64, Action) -> bool,
    commit: impl FnOnce(&DesktopStatus, i64, Action) -> Result<T, &'static str>,
) -> Result<T, &'static str> {
    if state.profile.is_empty() || !state.supported() {
        return Err("unsupported desktop placement");
    }
    match action {
        Action::Start => {
            lease.assert_agent_may_act()?;
            if state.launcher.is_some()
                || !state.missing.is_empty()
                || memory_blocker(state.memory, min_free_mb(cfg)).is_some()
            {
                return Err("desktop unavailable");
            }
        }
        Action::StopIdle(expected) => {
            if !idle_due(
                idle_stop_seconds(cfg),
                state.idle,
                lease.human_holds(),
                state.launcher,
                Some(expected),
            ) {
                return Err("not idle");
            }
        }
        Action::Stop(expected) | Action::OpenViewer(expected) | Action::AgentInput(expected) => {
            if !state
                .launcher
                .is_some_and(|current| current.same_process(expected))
            {
                return Err("stale launcher");
            }
            if matches!(action, Action::AgentInput(_)) {
                lease.assert_agent_may_act()?;
            }
        }
    }
    if !approve(state, lease.epoch, action) {
        return Err("permission denied");
    }
    commit(state, lease.epoch, action)
}
crate::hermes_cli::config::readers! {
    Cfg {
        auto_start => false,
        geometry,
    }
}

pub const HUMAN_LEASE_ABANDONED_WINDOWS: usize = 4;
pub const HUMAN_LEASE_ABANDONED_MIN_S: f64 = 600.0;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Cfg {
        geometry || "1440x900",
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cfg {
        auto_start => false,
    }
    Published {
        display ["DISPLAY"],
    }
}

crate::native::inputs::assign! {
    ChildEnv {
        set_home ["HOME"],
    }
}

crate::native::inputs::checks! {
    Published {
        has_display ["DISPLAY"] truthy,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn idle_owner_and_takeover() {
        let p = Launcher {
            pid: 100,
            born: 10.,
        };
        assert!(idle_due(60., Some(60.), false, Some(p), Some(p)));
        assert!(!idle_due(60., Some(599.), true, Some(p), Some(p)));
        assert!(idle_due(60., Some(600.), true, Some(p), Some(p)));
        assert!(!idle_due(
            60.,
            Some(600.),
            true,
            Some(p),
            Some(Launcher {
                pid: 100,
                born: 20.
            })
        ));
        assert!(!idle_due(0., Some(600.), false, Some(p), None));
        assert_eq!(pick_display(None, |n| n < 24), Some(24));
    }
}
