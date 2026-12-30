use crate::persistence::sqlite::admin::store::{AdminHost, SQLiteStoreAdmin, StoreAdmin};
use std::path::Path;
/// The host supplies the offline lease and holder checks for this profile.
pub fn cmd_set_journal_mode(
    path: Option<&Path>,
    target: &str,
    force: bool,
    configured: &str,
    host: Box<dyn AdminHost>,
) -> (i32, String) {
    let Some(path) = path else {
        return (1,"✗ Setting the journal mode needs a file-backed session store; this profile's store has no file.".into());
    };
    if !path.is_file() {
        return (
            1,
            format!("No database at {} (nothing to convert).", path.display()),
        );
    }
    if !matches!(target, "delete" | "wal") {
        return (1, "Expected delete or wal".into());
    }
    let mut db = SQLiteStoreAdmin::writable(path, host);
    let (current, after) = match StoreAdmin::set_journal_mode(&mut db, target, force) {
        Ok(v) => v,
        Err(e) => return (1, format!("✗ {e}")),
    };
    if !after.eq_ignore_ascii_case(target) {
        return (1, "journal mode mismatch".into());
    }
    if current == after {
        return (
            0,
            format!("✓ {} is already journal_mode={target}.", path.display()),
        );
    }
    let mut message = format!(
        "✓ {}: journal_mode {current} → {after} (header verified).",
        path.display()
    );
    if configured != target {
        message.push_str(&format!("\n  Note: config.yaml has database.journal_mode: {configured} — the next open would switch the file back. Set `database.journal_mode: {target}` in config.yaml to keep it."))
    }
    (0, message)
}
