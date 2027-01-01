//! Shared SQL ranges, session previews and cross-process FTS admission.
use crate::persistence::conversation::sessions::PREVIEW_MAX_CHARS;
pub use crate::persistence::sqlite::conversation::_store::sql_common::{
    escape_like, id_chunks, placeholders,
};
use rusqlite::Connection;
use serde_json::Value;
use std::{
    io,
    path::{Path, PathBuf},
    time::Duration,
};

pub const TITLE_SOURCE_DERIVED: &str = "derived";
pub const TITLE_SOURCE_LLM: &str = "llm";
pub const TITLE_SOURCE_USER: &str = "user";
pub const SQL_IN_CHUNK: usize = 900;
pub const RESET_END_REASONS: &[&str] = &[
    "session_reset",
    "session_switch",
    "idle",
    "daily",
    "suspended",
    "resume_pending_expired",
];
pub const RECOVERABLE_END_REASONS: &[&str] = &[
    "agent_close",
    "ws_orphan_reap",
    "superseded_by_resume",
    "startup_orphan_reap",
];
pub const FTS_REBUILD_DEFERRAL_KEY: &str = "fts_rebuild_deferral";
pub fn is_boundary_end_reason(reason: &str) -> bool {
    reason == "new_session" || RESET_END_REASONS.contains(&reason)
}
pub fn is_automatic_end_reason(reason: &str) -> bool {
    RECOVERABLE_END_REASONS.contains(&reason)
        || matches!(
            reason,
            "tui_shutdown" | "ws_disconnect" | "idle_timeout" | "lru_evict"
        )
}
pub fn ended_by_compression(row: &Value) -> bool {
    !row["ended_at"].is_null() && row["end_reason"] == "compression"
}
pub fn key_prefix_range(prefix: &str) -> Option<(String, String)> {
    let (i, last) = prefix.char_indices().next_back()?;
    let next = if last == '\u{d7ff}' {
        '\u{e000}'
    } else {
        char::from_u32(last as u32 + 1)?
    };
    Some((prefix.into(), format!("{}{next}", &prefix[..i])))
}
pub fn key_prefix_ranges_casefold(prefix: &str, limit: usize) -> Vec<(String, String)> {
    let mut variants = vec![String::new()];
    let mut bounded = vec![];
    for ch in prefix.chars().take(64) {
        if matches!(ch, '\0' | '\u{fffd}'..='\u{ffff}') {
            break;
        }
        let choices = [ch.to_ascii_lowercase(), ch.to_ascii_uppercase()];
        let n = if ch.is_ascii_alphabetic() { 2 } else { 1 };
        if variants.len() > limit / n {
            break;
        }
        let mut next = Vec::with_capacity(variants.len() * n);
        for s in &variants {
            for c in &choices[..n] {
                next.push(format!("{s}{c}"))
            }
        }
        variants = next;
        if ch != char::MAX {
            bounded.clone_from(&variants);
        }
    }
    bounded.iter().filter_map(|p| key_prefix_range(p)).collect()
}
pub fn shape_preview(raw: &str) -> String {
    const HEADER:&str="[STILL IN PROGRESS — this is the active request, restated after the compaction boundary because it was not finished yet. Continue it; do not start over.]";
    let s = raw.trim_start();
    let flat = s
        .strip_prefix(HEADER)
        .unwrap_or(s)
        .trim()
        .replace(['\n', '\r'], " ");
    let excerpt = |text: &str| text.split('\u{1e}').next().unwrap_or_default().to_owned();
    let text = if let Some(rest) = flat.strip_prefix("[IMPORTANT: The user has invoked the \"") {
        let name = rest.split('"').next().unwrap_or_default().trim();
        let label = if name.starts_with('/') {
            name.to_owned()
        } else {
            format!("/{name}")
        };
        let marker = if rest.contains(" skill bundle,") {
            " User instruction: "
        } else {
            "The user has provided the following instruction alongside the skill invocation: "
        };
        let instruction = rest
            .rsplit_once(marker)
            .map(|(_, t)| {
                excerpt(
                    t.split("  [Runtime note:")
                        .next()
                        .unwrap_or_default()
                        .split("  [Loaded as part of the ")
                        .next()
                        .unwrap_or_default(),
                )
            })
            .unwrap_or_default();
        let instruction = instruction.split_whitespace().collect::<Vec<_>>().join(" ");
        if instruction.is_empty() {
            label
        } else {
            format!("{label} — {instruction}")
        }
    } else if flat.starts_with("[IMPORTANT: The \"") && flat.contains("\" skill is auto-loaded.") {
        flat.rsplit_once("then run them with the terminal tool using the absolute path.")
            .map(|(_, t)| excerpt(t.trim_start()))
            .unwrap_or_default()
    } else {
        excerpt(&flat)
    };
    let mut chars = text.chars();
    let mut preview: String = chars.by_ref().take(PREVIEW_MAX_CHARS as usize).collect();
    if chars.next().is_some() {
        preview.push_str("...");
    }
    preview
}
pub fn stat_db_file_identity(path: &Path) -> Option<(u64, u64)> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let st = path.metadata().ok()?;
        (st.dev() != 0 && st.ino() != 0).then_some((st.dev(), st.ino()))
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        None
    }
}
pub fn is_advisory_lock_contention(e: &io::Error) -> bool {
    matches!(
        e.kind(),
        io::ErrorKind::WouldBlock | io::ErrorKind::PermissionDenied
    ) || matches!(e.raw_os_error(), Some(11 | 35 | 36))
}
pub fn json_or(raw: &str, fallback: Value) -> Value {
    serde_json::from_str(raw).unwrap_or(fallback)
}
pub(in crate::persistence::sqlite) fn canonical(path: &Path) -> PathBuf {
    let expanded = path
        .strip_prefix("~")
        .ok()
        .and_then(|p| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(p)));
    let path = expanded.as_deref().unwrap_or(path);
    let abs = std::path::absolute(path).unwrap_or_else(|_| path.to_owned());
    let mut rest = Vec::new();
    let mut current = abs.as_path();
    loop {
        if let Ok(mut p) = current.canonicalize() {
            for name in rest.into_iter().rev() {
                p.push(name);
            }
            return p;
        }
        let (Some(parent), Some(name)) = (current.parent(), current.file_name()) else {
            return abs;
        };
        rest.push(name);
        current = parent;
    }
}
pub fn path_is_under(path: &Path, root: &Path) -> bool {
    let (p, r) = (canonical(path), canonical(root));
    if p.components().any(|v| v == std::path::Component::ParentDir) {
        return false;
    }
    #[cfg(windows)]
    {
        PathBuf::from(p.to_string_lossy().to_lowercase())
            .starts_with(r.to_string_lossy().to_lowercase())
    }
    #[cfg(not(windows))]
    {
        p.starts_with(r)
    }
}

/// The SQLite transaction releases its OS locks on drop or process exit.
/// Keep the lock file in place so another process cannot open a second inode.
pub struct FtsRebuildAdmission(Option<Connection>);
impl Drop for FtsRebuildAdmission {
    fn drop(&mut self) {
        if let Some(db) = self.0.take() {
            let _ = db.execute_batch("ROLLBACK");
        }
    }
}
pub fn fts_rebuild_admission(
    path: Option<&Path>,
    timeout: Option<Duration>,
) -> Option<FtsRebuildAdmission> {
    let Some(path) = path else {
        return Some(FtsRebuildAdmission(None));
    };
    let mut name = canonical(path).into_os_string();
    name.push(".fts_rebuild.lock.sqlite");
    let db = Connection::open(PathBuf::from(name)).ok()?;
    db.busy_timeout(
        timeout
            .unwrap_or(Duration::from_secs(120))
            .min(Duration::from_millis(i32::MAX as u64)),
    )
    .ok()?;
    db.execute_batch("BEGIN IMMEDIATE").ok()?;
    Some(FtsRebuildAdmission(Some(db)))
}

crate::native::inputs::fields! {
    @module result_inputs;
    Record {
        acquired_at,
        pid,
        pidns,
        start_ticks,
    }
}

pub const FTS_REBUILD_LOCK_TIMEOUT_SECONDS: f64 = 120.0;
pub const FTS_REBUILD_LOCK_POLL_SECONDS: f64 = 0.1;
pub const LOCK_BREAK_REACQUIRE_SECONDS: f64 = 5.0;

crate::native::inputs::required! {
    Record {
        acquired_at,
        pid,
    }
    Row {
        end_reason,
        ended_at,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Record {
        pid ["pid"],
    }
}

crate::native::inputs::checks! {
    Record {
        acquired_at_is_not_null ["acquired_at"] ne => null,
    }
}
