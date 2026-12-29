//! Legacy hook dispatch. No Python installation, package sync or shim replacement.
use super::{_old_updater::HistoricalUpdate, _update_takeover::Completion};

pub const RETIRED: &[&str] = &[
    "_desktop_stamp_path",
    "_expected_windows_pe_machines",
    "_hermes_exe_shims",
    "_insert_python_pin",
    "_interpreter_scripts_dir",
    "_load_installable_optional_extras",
    "_parse_pe_machine",
    "_quarantine_running_hermes_exe",
    "_repair_broken_lazy_refresh_imports",
    "_run_install_with_heartbeat",
    "_run_package_only_install",
    "_run_quarantined_install",
    "_run_with_idle_timeout",
    "_self",
    "_verify_console_scripts_installed",
    "_verify_core_dependencies_installed",
    "_web_ui_build_needed",
    "_windows_native_machine",
    "_windows_shim_in_process_chain",
];

pub const INERT: &[&str] = &[
    "_detect_broken_lazy_refresh_imports",
    "_resolve_install_target_python",
    "_restore_quarantined_exes",
    "_write_web_ui_build_stamp",
];

pub fn dispatch(
    hook: &str,
    update: &mut HistoricalUpdate,
    run: impl FnOnce() -> Result<Completion, String>,
) -> Result<Option<i32>, String> {
    if INERT.contains(&hook) {
        return Ok(None);
    }
    if !RETIRED.contains(&hook) {
        return Err("unknown historical updater hook".into());
    }
    update.stop_for_relaunch(false, run).map(Some)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn retired_hooks_cannot_start_updates() {
        let mut state = HistoricalUpdate::default();
        for hook in RETIRED {
            assert!(dispatch(hook, &mut state, || panic!()).is_err());
        }
        for hook in INERT {
            assert_eq!(dispatch(hook, &mut state, || panic!()), Ok(None));
        }
    }
}
