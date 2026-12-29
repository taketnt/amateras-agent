//! Best-effort progress for an explicitly initiated local update.
use crate::utils::files::{atomic_json_write_with, WriteOptions};
use serde_json::json;
use std::{
    env, fs, io,
    path::{Path, PathBuf},
};

pub const STATUS_FILE_ENV: &str = "AMATERAS_UPDATE_STATUS_FILE";
pub const UI_SPAWNED_ENV: &str = "AMATERAS_UPDATE_UI_ACTIVE";
pub const MARKER_NAME: &str = ".amateras-update-in-progress";

pub fn discover(home: &Path, temp: &Path, exported: Option<&str>) -> Option<PathBuf> {
    if let Some(value) = exported.map(str::trim).filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(value));
    }
    let marker = fs::read_to_string(home.join(MARKER_NAME)).ok()?;
    let pid = marker
        .trim_start_matches('\u{feff}')
        .lines()
        .next()?
        .trim()
        .parse::<u32>()
        .ok()?;
    let candidate = temp.join(format!("amateras-update-status.{pid}"));
    (pid != 0 && candidate.is_file()).then_some(candidate)
}

pub fn status_file(home: &Path) -> Option<PathBuf> {
    discover(
        home,
        &env::temp_dir(),
        env::var(STATUS_FILE_ENV).ok().as_deref(),
    )
}

fn publish(path: &Path, message: &str) -> io::Result<()> {
    if !path
        .parent()
        .is_some_and(|p| p.as_os_str().is_empty() || p.is_dir())
    {
        return Err(io::ErrorKind::NotFound.into());
    }
    let options = WriteOptions {
        mode: Some(0o600),
        tmp_prefix: ".update-stage-",
        ..Default::default()
    };
    atomic_json_write_with(
        path,
        &json!({"status":"running","message":message}),
        &options,
        false,
        false,
    )
}

pub fn publish_stage(home: &Path, message: &str) {
    if let Some(path) = status_file(home) {
        let _ = publish(&path, message);
    }
}

fn ui_present_in_log(log: &str) -> bool {
    log.lines()
        .rev()
        .take(40)
        .any(|line| line.contains("app window") || line.contains("status panel pid="))
}

/// Only the installer may start a panel. Pass its inherited environment,
/// keeping the process environment isolated from concurrent updates.
pub fn ensure_panel(
    root: &Path,
    home: &Path,
    inherited: &mut std::collections::BTreeMap<String, String>,
    launch: impl FnOnce(&Path, &Path) -> io::Result<()>,
) -> bool {
    if !cfg!(target_os = "macos") || inherited.get(UI_SPAWNED_ENV).is_some_and(|s| !s.is_empty()) {
        return false;
    }
    let temp = inherited
        .get("TMPDIR")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(env::temp_dir);
    let Some(status) = discover(
        home,
        &temp,
        inherited.get(STATUS_FILE_ENV).map(String::as_str),
    ) else {
        return false;
    };
    let panel = root.join("scripts/desktop-update/update-panel.js");
    if !panel.is_file() {
        return false;
    }
    let log = home.join("logs/desktop-update-handoff.log");
    if log.is_file() {
        let Ok(bytes) = fs::read(log) else {
            return false;
        };
        let text = String::from_utf8_lossy(&bytes);
        let start = text.char_indices().rev().nth(7999).map_or(0, |(i, _)| i);
        if ui_present_in_log(&text[start..]) {
            return false;
        }
    }
    if launch(&panel, &status).is_err() {
        return false;
    }
    inherited.insert(UI_SPAWNED_ENV.into(), "1".into());
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_recent_renderer_activity_suppresses_the_panel() {
        assert!(ui_present_in_log("shim: status panel pid=231"));
        assert!(!ui_present_in_log(&format!(
            "app window\n{}",
            "line\n".repeat(40)
        )));
    }

    #[test]
    fn marker_selects_existing_file_and_never_publishes_completion() -> io::Result<()> {
        let dir = env::temp_dir().join(format!("amateras-stage-{}", std::process::id()));
        fs::create_dir(&dir)?;
        fs::write(dir.join(MARKER_NAME), "\u{feff}42\nmetadata")?;
        assert_eq!(discover(&dir, &dir, None), None);
        let path = dir.join("amateras-update-status.42");
        fs::write(&path, "")?;
        assert_eq!(discover(&dir, &dir, None), Some(path.clone()));
        assert_eq!(
            discover(&dir, &dir, Some(" override ")),
            Some(PathBuf::from("override"))
        );
        publish(&path, "準備中")?;
        let doc: serde_json::Value = serde_json::from_slice(&fs::read(path)?)?;
        assert_eq!(doc, json!({"status":"running","message":"準備中"}));
        fs::remove_dir_all(dir)
    }
}
