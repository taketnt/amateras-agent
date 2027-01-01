//! State diagnostics. No repair, WAL checkpoint, or pruning is triggered here.
use super::doctor_report::{Finding, Report};
use super::sizefmt::format_bytes;
use rusqlite::Connection;
use serde_json::{json, Value};
use std::path::Path;

pub const STATE_DB_SIZE_WARN_BYTES: u64 = 1 << 30;
pub const UNPRUNED_CACHE_WARN_BYTES: u64 = 1 << 30;

pub fn unpruned_cache_hogs(home: &Path, min_bytes: u64) -> Vec<(String, u64)> {
    let cache = home.join("cache");
    if !cache.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        return Vec::new();
    }
    let mut hogs = Vec::new();
    for entry in std::fs::read_dir(cache).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if matches!(name.as_str(), "scratch" | "terminal")
            || !entry.file_type().is_ok_and(|t| t.is_dir())
        {
            continue;
        }
        let mut stack = vec![entry.path()];
        let mut bytes = 0_u64;
        while let Some(dir) = stack.pop() {
            for child in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                let Ok(m) = child.path().symlink_metadata() else {
                    continue;
                };
                if m.is_dir() {
                    stack.push(child.path());
                } else if m.is_file() {
                    bytes = bytes.saturating_add(m.len());
                }
            }
        }
        if bytes >= min_bytes {
            hogs.push((name, bytes));
        }
    }
    hogs.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    hogs
}

/// Inspect an already-open, trusted local connection supplied by the caller.
pub fn state_db_stats(db: &Connection) -> rusqlite::Result<Value> {
    let number = |sql: &str| db.query_row(sql, [], |r| r.get::<_, u64>(0));
    let pages = number("PRAGMA page_count")?;
    let page_size = number("PRAGMA page_size")?;
    let journal: String = db.query_row("PRAGMA journal_mode", [], |r| r.get(0))?;
    let free = number("PRAGMA freelist_count")?;
    let messages = number("SELECT COUNT(*) FROM messages").ok();
    let sessions = number("SELECT COUNT(*) FROM sessions").ok();
    Ok(
        json!({"logical_size_bytes":pages.saturating_mul(page_size),"page_count":pages,
        "freelist_count":free,"messages":messages,"sessions":sessions,"journal_mode":journal}),
    )
}

#[derive(Default)]
pub struct StateFacts {
    pub stats: Value,
    pub holders: Option<usize>,
    pub live_writer: Option<bool>,
    pub structural_damage: bool,
    pub free_bytes: Option<u64>,
    pub directories: Option<Vec<String>>,
    pub memory_enabled: bool,
    pub cache_hogs: usize,
    pub cron_healthy: Option<bool>,
    pub checkpoint_healthy: Option<bool>,
}

pub fn check_state(r: &mut Report, cfg: &Value, facts: &StateFacts) -> Finding {
    let mut f = Finding::default();
    if facts.free_bytes == Some(0) {
        r.fail_and_issue(
            "Profile disk full",
            "",
            "Free disk space before writing state",
            &mut f.manual_issues,
        );
    }
    if let Some(dirs) = &facts.directories {
        for name in ["cron", "sessions", "logs", "skills", "memories"] {
            if name == "memories" && !facts.memory_enabled {
                continue;
            }
            if !dirs.iter().any(|s| s == name) {
                r.check_warn(name, "will be created on first use");
            }
        }
    }
    if facts.cache_hogs > 0 {
        r.check_warn(
            "Large unpruned cache directories",
            &facts.cache_hogs.to_string(),
        );
    }
    if facts.structural_damage {
        r.fail_and_issue(
            "Structural damage to state.db",
            "FTS rebuild cannot repair this",
            "Stop the gateway and inspect recovery options offline",
            &mut f.manual_issues,
        );
    }
    let stats = &facts.stats;
    for key in ["page_count", "freelist_count", "messages", "sessions"] {
        if let Some(n) = stats[key].as_u64() {
            r.check_info(&format!("state.db {key}: {n}"));
        }
    }
    if let Some(n) = facts.holders {
        r.check_info(&format!("{n} processes holding state.db"));
    }
    if let Some(bytes) = stats["logical_size_bytes"].as_u64() {
        let size = format_bytes(&json!(bytes));
        if bytes > STATE_DB_SIZE_WARN_BYTES {
            r.check_warn("Large state.db", &size);
            f.manual_issues
                .push("Review sessions.auto_prune and offline storage optimization".into());
        } else {
            r.check_info(&format!("state.db logical size {size}"));
        }
    }
    if stats["fts_rebuild_deferral"].is_object() {
        let detail = if stats["fts_rebuild_deferral"]["futile"] == true {
            "repeatedly blocked"
        } else {
            "deferred"
        };
        r.check_warn("FTS rebuild", detail);
    }
    if let Some(bytes) = stats["wal_size_bytes"].as_u64() {
        if bytes > 50 * 1024 * 1024 {
            r.check_warn("Large WAL file", &format_bytes(&json!(bytes)));
            let message = if facts.live_writer == Some(false) {
                "Review offline checkpoint of state.db"
            } else {
                "Confirm all state.db writers stopped before checkpointing"
            };
            f.manual_issues.push(message.into());
        } else if bytes > 10 * 1024 * 1024 {
            r.check_info(&format!("WAL {}", format_bytes(&json!(bytes))));
        }
    }
    for (label, healthy) in [
        ("Cron store", facts.cron_healthy),
        ("Checkpoint store", facts.checkpoint_healthy),
    ] {
        if healthy == Some(false) {
            r.fail_and_issue(
                label,
                "unavailable",
                &format!("Inspect {label}"),
                &mut f.manual_issues,
            );
        } else if healthy == Some(true) {
            r.check_ok(label, "");
        }
    }
    if let (Some(on), Some(off)) = (
        cfg["plugins"]["enabled"].as_array(),
        cfg["plugins"]["disabled"].as_array(),
    ) {
        let conflicts = on
            .iter()
            .filter(|id| id.is_string() && off.contains(id))
            .count();
        if conflicts > 0 {
            r.check_warn("Plugins in both lists", "disabled takes precedence");
            f.manual_issues
                .push(format!("Resolve {conflicts} conflicting plugin settings"));
        }
    }
    f
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new("TMPDIR", InputType::Text, None)]
};

pub const ORDERED_MALFORMED_DB_MARKERS: &[&str] = &[
    "malformed database schema",
    "database disk image is malformed",
];

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        reason => "",
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Report {
        backup_path,
        error,
        repaired,
        strategy,
    }
    Stats {
        fts_rebuild_deferral,
        fts_rebuild_pending,
        fts_storage_upgrade_needed,
        fts_tables,
        fts_teardown_pending,
        journal_mode || null,
        messages,
        page_count,
        sessions,
    }
}

crate::native::inputs::required! {
    Report {
        backup_path,
        error,
        fix,
        store,
    }
    Stats {
        journal_mode,
        messages,
        page_count,
        sessions,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Stats {
        fts_rebuild_pending_or_fts_teardown_pending ["fts_rebuild_pending", "fts_teardown_pending"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Deferral {
        attempts,
        futile,
        holder_pids || "unknown",
        holders_attempts,
    }
    Plugins {
        disabled,
    }
}

crate::native::inputs::checks! {
    Deferral {
        has_futile ["futile"] truthy,
    }
    Report {
        has_repaired ["repaired"] truthy,
    }
    Stats {
        has_fts_rebuild_pending ["fts_rebuild_pending"] truthy,
        has_fts_storage_upgrade_needed ["fts_storage_upgrade_needed"] truthy,
        has_fts_teardown_pending ["fts_teardown_pending"] truthy,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stats_do_not_create_missing_tables() {
        let db = Connection::open_in_memory().unwrap();
        db.execute("CREATE TABLE sessions(id TEXT)", []).unwrap();
        let stats = state_db_stats(&db).unwrap();
        assert_eq!(stats["sessions"], 0);
        assert!(stats["messages"].is_null());
    }

    #[test]
    fn large_wal_unknown_ownership_never_requests_automatic_repair() {
        let facts = StateFacts {
            stats: json!({"wal_size_bytes":52428801}),
            ..Default::default()
        };
        let f = check_state(&mut Report::default(), &Value::Null, &facts);
        assert_eq!(f.manual_issues.len(), 1);
        assert_eq!(f.fixed, 0);
    }
}
