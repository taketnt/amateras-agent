//! Profile-local preferences only. Changing the policy never launches an updater.
use super::plugins_cadence::{check_interval_hours, marker_path};
use crate::utils::env::is_truthy_value;
use serde_json::{json, Value};
use std::{fs, io, path::Path};

pub fn auto_update_state(config: &Value) -> Value {
    json!({"auto_apply":is_truthy_value(&config["plugins"]["auto_apply"],true),
        "check_hours":check_interval_hours(config)})
}

/// A failure here must not misreport an already committed preference as rolled back.
pub fn clear_check_marker(home: &Path) -> io::Result<()> {
    let path = marker_path(home);
    if home.is_symlink() || path.parent().is_some_and(Path::is_symlink) || path.is_symlink() {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    match fs::remove_file(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}
