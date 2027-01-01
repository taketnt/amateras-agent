//! Local update maintenance with explicit snapshot and restore authority.
use super::{backup_integrity::verify_offline, sqlite_safe_read::has_live_connection};
use crate::{cron::jobs_time::parse_aware, persistence::sqlite::admin::store::SQLiteStoreAdmin};
use serde_json::Value;
use std::path::Path;

pub const PRE_UPDATE_SNAPSHOT_KEEP: usize = 1;
pub const PRE_UPDATE_SNAPSHOT_MAX_FILE_SIZE: u64 = 1 << 30;

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum BackupMode {
    Off,
    Full,
    Quick,
}

pub fn resolve_pre_update_backup_mode(
    no_backup: bool,
    backup: bool,
    updates: &Value,
) -> BackupMode {
    if no_backup {
        return BackupMode::Off;
    }
    if backup {
        return BackupMode::Full;
    }
    let raw = &updates["pre_update_backup"];
    if raw == true {
        return BackupMode::Full;
    }
    if raw == false {
        return BackupMode::Off;
    }
    match raw
        .as_str()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "false" | "none" | "disabled" | "off" => BackupMode::Off,
        "true" | "full" | "zip" => BackupMode::Full,
        _ => BackupMode::Quick,
    }
}

pub fn format_time_ago(raw: &str, now: f64) -> String {
    let Some(start) = parse_aware(raw) else {
        return "recently".into();
    };
    let secs = (now - start) as u64;
    match secs {
        0..=59 => "just now".into(),
        60..=3599 => format!("{}m ago", secs / 60),
        3600..=86399 => format!("{}h ago", secs / 3600),
        _ => format!("{}d ago", secs / 86400),
    }
}

pub fn update_complete_message(pre: Option<&str>, post: Option<&str>) -> String {
    fn shown(s: &str) -> String {
        if s.as_bytes().first().is_some_and(u8::is_ascii_digit) {
            format!("v{s}")
        } else {
            s.into()
        }
    }
    let valid = |s: &&str| !s.is_empty() && !s.chars().any(char::is_control);
    match (pre.filter(valid), post.filter(valid)) {
        (Some(a), Some(b)) if a != b => format!("✓ Update complete! ({} → {})", shown(a), shown(b)),
        (_, Some(b)) => format!("✓ Update complete! ({})", shown(b)),
        _ => "✓ Update complete!".into(),
    }
}

pub fn tables_missing_after_restore(state: &Path, snapshot: &Path) -> Option<Vec<String>> {
    let source = SQLiteStoreAdmin::table_names_of(snapshot, 5.0).ok()?;
    let current = SQLiteStoreAdmin::table_names_of(state, 5.0).ok()?;
    Some(source.difference(&current).cloned().collect())
}

pub trait MaintenanceHost {
    fn authorize_backup(&self, home: &Path, mode: BackupMode) -> bool;
    fn backup(
        &mut self,
        home: &Path,
        mode: BackupMode,
        keep: usize,
        max_bytes: u64,
    ) -> Result<String, String>;
    fn authorize_restore(&self, state: &Path, snapshot: &Path) -> bool;
    /// Acquire an exclusive writer lease, recheck damage and all holders, keep
    /// a private copy including sidecars, then publish using SQLiteStoreAdmin.
    /// Never replace an unverified, locked or subsequently changed database.
    fn keep_and_restore_if_damaged(
        &mut self,
        state: &Path,
        snapshot: &Path,
    ) -> Result<bool, String>;
}

pub fn run_pre_update_backup(
    home: &Path,
    mode: BackupMode,
    host: &mut impl MaintenanceHost,
) -> Result<Option<String>, String> {
    if mode == BackupMode::Off {
        return Ok(None);
    }
    if !host.authorize_backup(home, mode) {
        return Err("backup not authorized".into());
    }
    let id = host.backup(
        home,
        mode,
        PRE_UPDATE_SNAPSHOT_KEEP,
        PRE_UPDATE_SNAPSHOT_MAX_FILE_SIZE,
    )?;
    if id.is_empty()
        || matches!(id.as_str(), "." | "..")
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
    {
        return Err("invalid backup identifier".into());
    }
    Ok(Some(id))
}

pub fn verify_and_restore_one_state_db(
    home: &Path,
    snapshot: &Path,
    host: &mut impl MaintenanceHost,
) -> Result<bool, String> {
    let state = home.join("state.db");
    if !host.authorize_restore(&state, snapshot) {
        return Err("restore not authorized".into());
    }
    if !home.symlink_metadata().is_ok_and(|m| m.is_dir())
        || !snapshot
            .symlink_metadata()
            .is_ok_and(|m| m.is_file() && m.len() <= PRE_UPDATE_SNAPSHOT_MAX_FILE_SIZE)
        || !state.symlink_metadata().is_ok_and(|m| m.is_file())
        || state.canonicalize().ok() == snapshot.canonicalize().ok()
        || has_live_connection(&state)
        || has_live_connection(snapshot)
    {
        return Err("restore requires distinct offline regular files".into());
    }
    let verify =
        |p: &Path| verify_offline(p, true, PRE_UPDATE_SNAPSHOT_MAX_FILE_SIZE)["valid"] == true;
    if verify(&state) {
        return Ok(false);
    }
    if !verify(snapshot) {
        return Err("invalid state snapshot".into());
    }
    if !host.keep_and_restore_if_damaged(&state, snapshot)? {
        return Ok(false);
    }
    if !verify(&state)
        || !tables_missing_after_restore(&state, snapshot).is_some_and(|v| v.is_empty())
    {
        return Err("restored state unverified; keep original and snapshot".into());
    }
    Ok(true)
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[
        Input::new("AMATERAS_ACTION_ID", InputType::Text, None),
        Input::new("AMATERAS_CUA_DRIVER_CMD", InputType::Text, None),
        Input::new("HOME", InputType::Text, None),
        Input::new("TERM", InputType::Text, None),
    ]
};

crate::hermes_cli::config::readers! {
    Cfg {
        updates => {},
    }
}

pub fn matches_bytecode_compile_skip_dirs(value: &str) -> bool {
    matches!(value, "tests" | "evals" | "venv" | "node_modules")
}

pub const ORDERED_SQLITE_FILE_SUFFIXES: &[&str] = &["", "-wal", "-shm", "-journal"];

pub fn lookup_backup_mode_aliases(key: &str) -> Option<&'static str> {
    match key {
        "off" | "false" | "none" | "disabled" => Some("off"),
        "full" | "zip" | "true" => Some("full"),
        "quick" => Some("quick"),
        _ => None,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Result {
        cleaned,
        relocated,
        updated,
        user_modified,
    }
    State {
        last_run_at,
        last_run_summary || "",
        last_run_summary_shown_at,
    }
}

pub const COPY_ASIDE_TIMEOUT_S: usize = 1800;

crate::native::inputs::fields! {
    @module runtime_inputs;
    StopResult {
        unrecovered,
    }
}

crate::native::inputs::required! {
    Notice {
        drift,
        interrupted,
        legacy_inline,
    }
    Result {
        cleaned,
        copied,
        relocated,
        updated,
        user_modified,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Line {
        path ["PATH"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cfg {
        updates => {},
    }
    Now {
        message => "unknown error",
        size,
        valid,
    }
    Ok {
        size,
        valid,
    }
    Restored {
        message => "unknown error",
        valid,
    }
    SnapCheck {
        message => "unknown error",
        valid,
    }
}

crate::native::inputs::assign! {
    State {
        set_last_run_summary_shown_at ["last_run_summary_shown_at"],
    }
}

crate::native::inputs::checks! {
    Now {
        size_is_null ["size"] eq => null,
        valid_is_null ["valid"] eq => null,
        valid_is_true ["valid"] eq => true,
    }
    Ok {
        has_valid ["valid"] truthy,
        size_is_null ["size"] eq => null,
        valid_is_null ["valid"] eq => null,
    }
    Restored {
        valid_is_false ["valid"] eq => false,
    }
    Result {
        has_cleaned ["cleaned"] truthy,
        has_relocated ["relocated"] truthy,
        has_updated ["updated"] truthy,
        has_user_modified ["user_modified"] truthy,
    }
    SnapCheck {
        has_valid ["valid"] truthy,
    }
    State {
        has_last_run_at ["last_run_at"] truthy,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn backup_precedence() {
        let settings = json!({"pre_update_backup":"ZIP"});
        assert_eq!(
            resolve_pre_update_backup_mode(true, true, &settings),
            BackupMode::Off
        );
        assert_eq!(
            resolve_pre_update_backup_mode(false, false, &settings),
            BackupMode::Full
        );
        assert_eq!(
            resolve_pre_update_backup_mode(false, false, &json!({})),
            BackupMode::Quick
        );
    }

    #[test]
    fn summary_and_times() {
        assert_eq!(format_time_ago("1970-01-01T00:00:00Z", 3600.0), "1h ago");
        assert_eq!(
            update_complete_message(Some("1"), Some("v2")),
            "✓ Update complete! (v1 → v2)"
        );
    }
}
