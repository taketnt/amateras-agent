//! Stable cause labels for SQLite, session fencing, WAL and integrity failures.
use rusqlite::Error;

pub const STATE_DB_APPLICATION_ID_OFFSET: u64 = 68;
pub const STATE_DB_GENERATION_KEY: &str = "db_file_generation";
pub const PERSISTENCE_ERROR_CAUSES: &[&str] = &[
    "locked",
    "compression",
    "compression_closed",
    "turn_lease",
    "corrupt",
    "fts_index",
    "replaced",
    "deleted_wal",
    "disk",
    "session_row_missing",
    "unknown",
];
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StateError {
    CompressionSessionClosed(String),
    CompressionSessionBusy,
    SessionCompressionInProgress,
    PruneRowUnresolved,
    PruneRowStale,
    HeldRowRewritten,
    SessionTurnLeaseLost,
    SessionActiveWriteGuard,
    StateDbReplaced,
    DeletedWalGeneration,
    StateDbCorrupt,
}
impl StateError {
    pub fn cause(&self) -> &'static str {
        match self {
            Self::CompressionSessionClosed(_) => "compression_closed",
            Self::CompressionSessionBusy | Self::SessionCompressionInProgress => "compression",
            Self::SessionTurnLeaseLost => "turn_lease",
            Self::StateDbReplaced => "replaced",
            Self::DeletedWalGeneration => "deleted_wal",
            Self::StateDbCorrupt => "corrupt",
            _ => "unknown",
        }
    }
}
impl std::fmt::Display for StateError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self{
            Self::CompressionSessionClosed(id)=>write!(f,"Session {id:?} is closed by compression. Use its live continuation."),
            Self::CompressionSessionBusy|Self::SessionCompressionInProgress=>f.write_str("Session is being compressed"),
            Self::SessionTurnLeaseLost=>f.write_str("Session turn lease lost"),
            Self::StateDbReplaced=>f.write_str("state.db was replaced underneath the gateway. Further writes are refused."),
            Self::DeletedWalGeneration=>f.write_str("A deleted state.db-wal or deleted state.db-shm remains open. Stop all Amateras processes before recovery."),
            Self::StateDbCorrupt=>f.write_str("Database corruption detected. Refusing writes and checkpoints until recovery."),
            _=>write!(f,"{self:?}"),
        }
    }
}
impl std::error::Error for StateError {}
fn any(s: &str, parts: &[&str]) -> bool {
    parts.iter().any(|p| s.contains(*p))
}
fn code(e: &Error) -> Option<i32> {
    if let Error::SqliteFailure(err, _) = e {
        Some(err.extended_code)
    } else {
        None
    }
}
pub fn is_no_more_rows(e: &Error) -> bool {
    matches!(e, Error::QueryReturnedNoRows)
        || e.to_string()
            .to_lowercase()
            .contains("no more rows available")
}
pub fn is_transient_sqlite_error(e: &Error) -> bool {
    matches!(e, Error::SqliteFailure(..))
        && (matches!(code(e).map(|v| v & 255), Some(5 | 6 | 17))
            || any(
                &e.to_string().to_lowercase(),
                &[
                    "disk i/o error",
                    "database is locked",
                    "database table is locked",
                    "busy",
                ],
            ))
}
pub fn is_malformed_schema_error(e: &Error) -> bool {
    e.to_string()
        .to_lowercase()
        .contains("malformed database schema")
}
fn classify(text: &str, code: Option<i32>) -> &'static str {
    let s = &text.to_lowercase();
    let malformed = any(
        s,
        &[
            "malformed",
            "file is not a database",
            "not a database",
            "database corruption",
        ],
    );
    let fts = s.match_indices("messages_fts").any(|(i, _)| {
        !s[..i]
            .chars()
            .next_back()
            .is_some_and(|c| c.is_alphanumeric() || c == '_')
    });
    if code == Some(267)
        || (code.is_none()
            && fts
            && (malformed || (s.starts_with("fts5:") && s.contains("corrupt"))))
    {
        return "fts_index";
    }
    match code.map(|v| v & 255) {
        Some(5 | 6 | 17) => return "locked",
        Some(11 | 26) => return "corrupt",
        Some(13) => return "disk",
        _ if code == Some(787) => return "session_row_missing",
        _ => {}
    }
    if s.contains("turn lease") {
        "turn_lease"
    } else if s.contains("closed by compression") {
        "compression_closed"
    } else if any(s, &["being compressed", "compression lease"]) {
        "compression"
    } else if any(s, &["deleted state.db-wal", "deleted state.db-shm"]) {
        "deleted_wal"
    } else if s.contains("was replaced underneath") {
        "replaced"
    } else if malformed {
        "corrupt"
    } else if any(s, &["locked", "busy"]) {
        "locked"
    } else if s.contains("foreign key constraint failed") {
        "session_row_missing"
    } else if any(
        s,
        &[
            "disk",
            "readonly",
            "read-only",
            "no space left on device",
            "not enough space",
            "enospc",
        ],
    ) {
        "disk"
    } else {
        "unknown"
    }
}
pub fn classify_persistence_error(e: &Error) -> &'static str {
    classify(&e.to_string(), code(e))
}
pub fn classify_message(text: &str) -> &'static str {
    classify(text, None)
}

crate::native::failure::named! {
    CompressionSessionBusyError: ["RuntimeError", "Exception"],
    SessionCompressionInProgressError: ["CompressionSessionBusyError", "RuntimeError", "Exception"],
    PruneRowUnresolvedError: ["RuntimeError", "Exception"],
    PruneRowStaleError: ["PruneRowUnresolvedError", "RuntimeError", "Exception"],
    HeldRowRewrittenError: ["RuntimeError", "Exception"],
    SessionTurnLeaseLostError: ["RuntimeError", "Exception"],
    SessionActiveWriteGuardError: ["RuntimeError", "Exception"],
    StateDbReplacedError: ["RuntimeError", "Exception"],
    DeletedWalGenerationError: ["StateDbReplacedError", "RuntimeError", "Exception"],
}
