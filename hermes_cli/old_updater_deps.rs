//! Compatibility entry points for an already running updater. A stopped
//! process cannot proceed to an obsolete dependency or process operation.
use super::managed_uv::{Stop, StopReason};
use serde_json::Value;

pub fn _capture_active_lazy_features(stop: Stop) -> ! {
    stop(
        "hermes_cli.old_updater_deps._capture_active_lazy_features",
        StopReason::Reload,
    )
}

pub fn _refresh_active_lazy_features(stop: Stop) -> ! {
    stop(
        "hermes_cli.old_updater_deps._refresh_active_lazy_features",
        StopReason::Import,
    )
}

pub fn _refresh_active_memory_provider_dependencies(stop: Stop) -> ! {
    stop(
        "hermes_cli.old_updater_deps._refresh_active_memory_provider_dependencies",
        StopReason::Import,
    )
}

pub fn _npm_lockfile_changed(stop: Stop) -> ! {
    stop(
        "hermes_cli.old_updater_deps._npm_lockfile_changed",
        StopReason::Reload,
    )
}

pub fn _update_node_dependencies(stop: Stop) -> ! {
    stop(
        "hermes_cli.old_updater_deps._update_node_dependencies",
        StopReason::Reload,
    )
}

pub fn _rebuild_desktop_after_update(stop: Stop) -> ! {
    stop(
        "hermes_cli.old_updater_deps._rebuild_desktop_after_update",
        StopReason::Reload,
    )
}

pub fn _write_update_incomplete_marker(stop: Stop) -> ! {
    stop(
        "hermes_cli.old_updater_deps._write_update_incomplete_marker",
        StopReason::Reload,
    )
}

pub fn _path_uid(stop: Stop) -> ! {
    stop(
        "hermes_cli.old_updater_deps._path_uid",
        StopReason::Reload,
    )
}

pub fn _leftover_pausable_gateway_pids(stop: Stop) -> ! {
    stop(
        "hermes_cli.old_updater_deps._leftover_pausable_gateway_pids",
        StopReason::Reload,
    )
}

pub fn _ledger_manual_serve_holders(stop: Stop) -> ! {
    stop(
        "hermes_cli.old_updater_deps._ledger_manual_serve_holders",
        StopReason::Reload,
    )
}

pub fn _orphaned_desktop_backend_pids(stop: Stop) -> ! {
    stop(
        "hermes_cli.old_updater_deps._orphaned_desktop_backend_pids",
        StopReason::Reload,
    )
}

pub fn _ledger_reapable_backend_pids(stop: Stop) -> ! {
    stop(
        "hermes_cli.old_updater_deps._ledger_reapable_backend_pids",
        StopReason::Reload,
    )
}

pub fn _handoff_reapable_backend_pids(stop: Stop) -> ! {
    stop(
        "hermes_cli.old_updater_deps._handoff_reapable_backend_pids",
        StopReason::Reload,
    )
}

pub fn _stop_process_trees(stop: Stop) -> ! {
    stop(
        "hermes_cli.old_updater_deps._stop_process_trees",
        StopReason::Reload,
    )
}

pub fn _relaunch_stopped_serves(token: &Value, relaunch: impl FnOnce(&Value)) {
    relaunch(token);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relaunch_preserves_the_explicit_handoff() {
        let token = serde_json::json!({"servers":[1,2]});
        let mut called = false;
        _relaunch_stopped_serves(&token, |value| {
            assert!(std::ptr::eq(value, &token));
            called = true;
        });
        assert!(called);
    }

    #[test]
    #[should_panic(expected = "Import:hermes_cli.old_updater_deps._refresh_active_lazy_features")]
    fn no_implicit_dependency_installation() {
        _refresh_active_lazy_features(|name, reason| panic!("{reason:?}:{name}"));
    }
}
