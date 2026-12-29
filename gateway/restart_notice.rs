use crate::utils::files::atomic_json_write;
use serde_json::json;
use std::{
    io,
    path::{Path, PathBuf},
};
pub const PLANNED_RESTART_MARKER_FILENAME: &str = ".restart_pending.json";
pub fn planned_restart_marker_path(process_home: &Path) -> PathBuf {
    process_home.join(PLANNED_RESTART_MARKER_FILENAME)
}
pub fn write_planned_restart_marker(
    process_home: &Path,
    now: f64,
    via_service: bool,
    detached: bool,
) -> io::Result<()> {
    if !now.is_finite() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid restart timestamp",
        ));
    }
    atomic_json_write(
        &planned_restart_marker_path(process_home),
        &json!({"requested_at":now,"via_service":via_service,"detached":detached}),
    )
}
pub fn clear_planned_restart_marker(process_home: &Path) -> io::Result<()> {
    match std::fs::remove_file(planned_restart_marker_path(process_home)) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}
