//! Best-effort per-terminal --continue state.
use crate::amateras_constants::get_amateras_home;
use crate::persistence::conversation::{lineage::LineageRepository, sessions::SessionRepository};
use crate::persistence::core::identity::SessionId;
use crate::utils::files::{atomic_json_write_with, unlink_files_older_than, WriteOptions};
use serde_json::{json, Value};
use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const STALE: f64 = 30.0 * 86400.0;
const IDS: &[&str] = &[
    "ZELLIJ_PANE_ID",
    "TMUX_PANE",
    "KITTY_WINDOW_ID",
    "WEZTERM_PANE",
    "TERM_SESSION_ID",
    "WT_SESSION",
];

fn sanitize(raw: &str) -> String {
    raw.trim()
        .trim_matches('/')
        .chars()
        .take(120)
        .map(|c| {
            if c.is_ascii_alphanumeric() || "._-".contains(c) {
                c
            } else {
                '-'
            }
        })
        .collect()
}

pub fn terminal_id(tty: Option<&str>, env: impl Fn(&str) -> Option<String>) -> Option<String> {
    if let Some(name) = tty.filter(|s| !s.is_empty()) {
        return Some(format!("tty-{}", sanitize(name)));
    }
    IDS.iter().find_map(|key| {
        env(key)
            .filter(|s| !s.is_empty())
            .map(|s| format!("{}-{}", key.to_ascii_lowercase(), sanitize(&s)))
    })
}

#[cfg(target_os = "macos")]
fn tty_device(fd: usize) -> Option<PathBuf> {
    use std::os::unix::fs::{FileTypeExt, MetadataExt};
    let input = std::fs::metadata(format!("/dev/fd/{fd}")).ok()?;
    if !input.file_type().is_char_device() {
        return None;
    }
    std::fs::read_dir("/dev").ok()?.flatten().find_map(|entry| {
        let name = entry.file_name();
        let name = name.to_str()?;
        if !name.starts_with("tty") || name == "tty" {
            return None;
        }
        let meta = entry.metadata().ok()?;
        (meta.file_type().is_char_device() && meta.rdev() == input.rdev()).then(|| entry.path())
    })
}

#[cfg(not(target_os = "macos"))]
fn tty_device(fd: usize) -> Option<PathBuf> {
    std::fs::read_link(format!("/proc/self/fd/{fd}"))
        .ok()
        .filter(|p| p.starts_with("/dev"))
}

pub fn get_terminal_id() -> Option<String> {
    let tty = [
        std::io::stdin().is_terminal(),
        std::io::stdout().is_terminal(),
    ]
    .into_iter()
    .enumerate()
    .filter(|(_, yes)| *yes)
    .find_map(|(fd, _)| tty_device(fd));
    terminal_id(tty.as_deref().and_then(Path::to_str), |key| {
        std::env::var(key).ok()
    })
}

pub fn is_enabled(config: &Value) -> bool {
    config["session"]["terminal_continue"]
        .as_bool()
        .unwrap_or(true)
}

fn now() -> Option<f64> {
    Some(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()?
            .as_secs_f64(),
    )
}

fn path() -> Option<PathBuf> {
    let dir = get_amateras_home().ok()?.join("terminal-sessions");
    let path = dir.join(get_terminal_id()?);
    (!dir.is_symlink() && !path.is_symlink()).then_some(path)
}

pub fn write_breadcrumb(session_id: &str, cwd: Option<&Path>, config: &Value) {
    if session_id.is_empty() || !is_enabled(config) {
        return;
    }
    let (Some(dest), Some(ts)) = (path(), now()) else {
        return;
    };
    let Some(cwd) = cwd
        .filter(|p| !p.as_os_str().is_empty())
        .map(Path::to_owned)
        .or_else(|| std::env::current_dir().ok())
    else {
        return;
    };
    let data = json!({"session_id":session_id,"cwd":cwd.to_string_lossy(),"ts":ts});
    let opts = WriteOptions {
        mode: Some(0o600),
        ..Default::default()
    };
    if atomic_json_write_with(&dest, &data, &opts, false, false).is_ok() {
        if let Some(dir) = dest.parent() {
            unlink_files_older_than(dir, "*", STALE, Some(ts));
        }
    }
}

fn parse(raw: &str, ts: f64) -> Option<Value> {
    let data: Value = serde_json::from_str(raw.trim_start_matches('\u{feff}')).ok()?;
    if data["session_id"].as_str()?.trim().is_empty()
        || data["ts"].as_f64().is_some_and(|stamp| ts - stamp > STALE)
    {
        return None;
    }
    Some(data)
}

pub fn read_breadcrumb() -> Option<Value> {
    parse(&std::fs::read_to_string(path()?).ok()?, now()?)
}

pub fn resolve_breadcrumb_session(
    config: &Value,
    sessions: &impl SessionRepository,
    lineage: &impl LineageRepository,
) -> Option<String> {
    if !is_enabled(config) {
        return None;
    }
    let id = SessionId(read_breadcrumb()?["session_id"].as_str()?.trim().to_owned());
    sessions.get(id.clone()).ok()??;
    Some(
        lineage
            .tip(id.clone())
            .ok()
            .filter(|v| !v.0.is_empty())
            .unwrap_or(id)
            .0,
    )
}

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        session_id || "",
        ts,
    }
}

pub const STALE_AFTER_SECONDS: usize = 30 * 24 * 60 * 60;

crate::native::inputs::fields! {
    @module option_inputs;
    Crumb {
        session_id || "",
    }
}

crate::native::inputs::normalized! {
    Crumb {
        session_id_strip ["session_id"] trim true true => "",
    }
    Data {
        session_id_strip ["session_id"] trim true true => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminal_order_and_bounds() {
        assert_eq!(
            terminal_id(Some("/dev/pts/3"), |_| Some("x".into())).as_deref(),
            Some("tty-dev-pts-3")
        );
        assert_eq!(
            terminal_id(None, |k| (k == "TMUX_PANE").then(|| "%2".into())).as_deref(),
            Some("tmux_pane--2")
        );
        assert!(terminal_id(None, |_| None).is_none());
        assert_eq!(sanitize(&"あ".repeat(200)).len(), 120);
    }

    #[test]
    fn session_gate_and_expiry() {
        assert!(is_enabled(&Value::Null));
        assert!(!is_enabled(&json!({"session":{"terminal_continue":false}})));
        let data = r#"{"session_id":"one","ts":1}"#;
        assert!(parse(data, STALE + 1.0).is_some());
        assert!(parse(data, STALE + 2.0).is_none());
        assert!(parse("{}", 1.0).is_none());
    }
}
