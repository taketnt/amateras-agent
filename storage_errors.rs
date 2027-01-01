//! Preserve SQLite error-code precedence across storage and RPC boundaries.
const CORRUPT: &[&str] = &["malformed", "not a database", "database corruption"];
const FULL: &[&str] = &[
    "no space left on device",
    "not enough space",
    "database or disk is full",
    "disk full",
    "full disk",
    "enospc",
    "disk quota exceeded",
];
fn any(text: &str, markers: &[&str]) -> bool {
    markers.iter().any(|m| text.contains(m))
}
pub fn is_malformed_db_error(e: &rusqlite::Error) -> bool {
    e.sqlite_error().is_some()
        && any(
            &e.to_string().to_lowercase(),
            &[
                "malformed database schema",
                "database disk image is malformed",
            ],
        )
}
pub fn is_sqlite_lock_error(code: Option<i32>, message: &str) -> bool {
    code.map_or_else(
        || any(&message.to_lowercase(), &["locked", "busy"]),
        |c| matches!(c & 255, 5 | 6 | 17),
    )
}
pub fn is_disk_full_error(code: Option<i32>, message: &str) -> bool {
    code.is_some_and(|c| c & 255 == 13) || any(&message.to_lowercase(), FULL)
}
pub fn is_fts_scoped_corruption_error(code: Option<i32>, message: &str) -> bool {
    if let Some(c) = code {
        return c == 267;
    }
    let text = message.to_lowercase();
    text.split(|c: char| !c.is_alphanumeric() && c != '_')
        .any(|s| s.starts_with("messages_fts"))
        && ((text.starts_with("fts5:") && text.contains("corrupt")) || any(&text, CORRUPT))
}
pub fn fts_index_in_finding(s: &str) -> Option<&str> {
    let table = if let Some(t) = s.strip_prefix("malformed inverted index for FTS5 table ") {
        let (db, table) = t.split_once('.')?;
        if db.is_empty() || !db.chars().all(|c| c.is_alphanumeric() || c == '_') {
            return None;
        }
        table
    } else {
        let (detail, table) = s.strip_prefix("fts5: ")?.split_once(" table \"")?;
        if detail.contains('"') {
            return None;
        }
        table
    };
    let name = table.strip_suffix('"').unwrap_or(table);
    matches!(name, "messages_fts" | "messages_fts_trigram").then_some(name)
}
pub fn classify_persistence_error(code: Option<i32>, message: &str) -> &'static str {
    if is_fts_scoped_corruption_error(code, message) {
        return "fts_index";
    }
    if code.is_some() && is_sqlite_lock_error(code, message) {
        return "locked";
    }
    if code == Some(787) {
        return "session_row_missing";
    }
    let text = message.to_lowercase();
    let cases: &[(&[&str], &str)] = &[
        (&["turn lease"], "turn_lease"),
        (&["closed by compression"], "compression_closed"),
        (&["being compressed", "compression lease"], "compression"),
        (
            &["deleted state.db-wal", "deleted state.db-shm"],
            "deleted_wal",
        ),
        (&["was replaced underneath"], "replaced"),
        (CORRUPT, "corrupt"),
        (&["locked", "busy"], "locked"),
        (&["foreign key constraint failed"], "session_row_missing"),
    ];
    for &(markers, bucket) in cases {
        if any(&text, markers) {
            return bucket;
        }
    }
    if is_disk_full_error(code, &text) || any(&text, &["disk", "readonly", "read-only"]) {
        "disk"
    } else {
        "unknown"
    }
}
pub fn sqlite_cause(e: &rusqlite::Error) -> &'static str {
    classify_persistence_error(e.sqlite_error().map(|v| v.extended_code), &e.to_string())
}

pub const ORDERED_DB_CORRUPTION_MARKERS: &[&str] = &[
    "malformed",
    "file is not a database",
    "not a database",
    "database corruption",
];

crate::native::patterns::compiled!(FTS_OBJECT_PATTERN, r#"\bmessages_fts\w*"#);

crate::native::patterns::compiled!(
    FTS_INDEX_FINDING_PATTERN,
    r#"\A(?:(?:malformed inverted index for FTS5 table \w+\.|fts5: [^"]* table ")(messages_fts(?:_trigram)?)"?)\z"#
);

crate::native::inputs::selectors! {
    @module membership;
    Text {
        busy ["busy"],
        corrupt ["corrupt"],
        locked ["locked"],
    }
}
