//! Sessions-only gateways serve interactive sessions without a platform or cron ticker.
use serde_json::{json, Value};
use std::{
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};
pub const SESSIONS_ONLY_FLAG: &str = "--sessions-only";
pub const SESSIONS_ONLY_FIRE_ERROR: &str =
    "This gateway serves sessions only. Start the full gateway to run scheduled jobs.";
pub const SESSIONS_ONLY_RECONCILE_ERROR:&str="This gateway serves sessions only. Start the full gateway to enable messaging and scheduled jobs.";
static ACTIVE: AtomicBool = AtomicBool::new(false);
#[derive(Default)]
pub struct RunnerMode {
    sessions_only: bool,
}
impl RunnerMode {
    pub fn from_args(args: &[String]) -> Self {
        let mut mode = Self::default();
        apply_sessions_only(&mut mode, args.iter().any(|arg| arg == SESSIONS_ONLY_FLAG));
        mode
    }
    pub fn require_platforms(&self) -> Result<(), &'static str> {
        if self.sessions_only {
            Err(SESSIONS_ONLY_RECONCILE_ERROR)
        } else {
            Ok(())
        }
    }
    pub fn require_scheduled_fire(&self, manual: bool) -> Result<(), &'static str> {
        if !manual && self.sessions_only {
            Err(SESSIONS_ONLY_FIRE_ERROR)
        } else {
            Ok(())
        }
    }
}
pub fn enable_sessions_only(runner: &mut RunnerMode) {
    runner.sessions_only = true;
    ACTIVE.store(true, Ordering::Release)
}
pub fn apply_sessions_only(runner: &mut RunnerMode, value: bool) {
    if value {
        enable_sessions_only(runner)
    }
}
pub fn reset_sessions_only() {
    ACTIVE.store(false, Ordering::Release)
}
pub fn sessions_only_active() -> bool {
    ACTIVE.load(Ordering::Acquire)
}
pub fn runner_sessions_only(runner: &RunnerMode) -> bool {
    runner.sessions_only
}
pub fn identity_fields() -> Value {
    if sessions_only_active() {
        json!({"sessions_only":true})
    } else {
        json!({})
    }
}
/// The supervisor supplies a verified live pid. Never trust the file alone.
pub fn running_gateway_is_sessions_only(home: &Path, pid: u32) -> bool {
    if !home.is_absolute() || pid == 0 {
        return false;
    }
    let file = home.join("gateway.pid");
    if file.is_symlink()
        || !file
            .metadata()
            .is_ok_and(|m| m.is_file() && m.len() <= 65536)
    {
        return false;
    }
    let Some(record) = super::status::read_json_file(&file, true) else {
        return false;
    };
    record["pid"].as_u64() == Some(u64::from(pid))
        && record["argv"]
            .as_array()
            .is_some_and(|v| v.iter().any(|s| s == SESSIONS_ONLY_FLAG))
}
pub fn owner_is_sessions_only(
    home: &Path,
    root: &Path,
    expected_pid: Option<u32>,
    live_pid: impl Fn(&Path) -> Option<u32>,
) -> bool {
    for owner in [home, root] {
        if let Some(pid) =
            live_pid(&owner.join("gateway.pid")).filter(|p| expected_pid.is_none_or(|id| id == *p))
        {
            return running_gateway_is_sessions_only(owner, pid);
        }
    }
    false
}

#[test]
fn owner_mode_reads_bom_and_requires_live_pid_match() {
    use std::{
        fs,
        sync::atomic::{AtomicUsize, Ordering},
    };
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let root = std::env::temp_dir().join(format!(
        "aa-mode-{}-{}-{}",
        std::process::id(),
        crate::cron::jobs_time::now_epoch(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir(&root).unwrap();
    let file = root.join("gateway.pid");
    fs::write(
        &file,
        format!(
            "\u{feff}{}",
            json!({"pid":55,"argv":["run",SESSIONS_ONLY_FLAG]})
        ),
    )
    .unwrap();
    let live = |p: &Path| (p == file).then_some(55);
    assert!(owner_is_sessions_only(
        &root.join("satellite"),
        &root,
        None,
        live
    ));
    assert!(!owner_is_sessions_only(&root, &root, Some(56), live));
    assert!(!running_gateway_is_sessions_only(&root, 99));
    fs::write(&file, "55").unwrap();
    assert!(!running_gateway_is_sessions_only(&root, 55));
    fs::remove_dir_all(root).unwrap();
    let mode = RunnerMode {
        sessions_only: true,
    };
    assert!(runner_sessions_only(&mode));
    assert!(mode.require_platforms().is_err());
    assert!(mode.require_scheduled_fire(false).is_err());
    assert!(mode.require_scheduled_fire(true).is_ok());
}

crate::native::inputs::fields! {
    @module result_inputs;
    Record {
        argv,
        pid,
    }
}
