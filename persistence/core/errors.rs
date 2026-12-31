//! Backend-independent storage failures. Expected negative outcomes such as an
//! absent optional row or a lost compare-and-swap remain normal return values.
use super::identity::SessionId;
use std::fmt::{self, Display, Formatter};

pub const PERSISTENCE_ERROR_CAUSES: [&str; 11] = [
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RewindRefusalReason {
    HistoryChanged,
    TargetUnidentified,
    TargetChanged,
    HandoffLost,
}
impl RewindRefusalReason {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::HistoryChanged => "history_changed",
            Self::TargetUnidentified => "target_unidentified",
            Self::TargetChanged => "target_changed",
            Self::HandoffLost => "handoff_lost",
        }
    }
    pub const fn message(self) -> &'static str {
        match self {
            Self::HistoryChanged => "session history changed before the rewind could be persisted",
            Self::TargetUnidentified => "rewind target has no durable row identity",
            Self::TargetChanged => "rewind target changed before it could be persisted",
            Self::HandoffLost => "rewind did not retain its compaction handoff",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StaleFenceKind {
    StaleEpoch,
    StaleGeneration,
    RevisionConflict,
}
impl StaleFenceKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::StaleEpoch => "stale_epoch",
            Self::StaleGeneration => "stale_generation",
            Self::RevisionConflict => "revision_conflict",
        }
    }
}

fn one_line(text: Option<&str>, limit: usize) -> Option<String> {
    let out: String = text?
        .split_whitespace()
        .enumerate()
        .flat_map(|(i, word)| (i > 0).then_some(' ').into_iter().chain(word.chars()))
        .filter(|c| {
            if c.is_control() {
                return false;
            }
            // Rust's debug escaping can escape combining marks even after
            // a printable prefix. Preserve decomposed text in refusal fields.
            if matches!(*c, '\u{0300}'..='\u{036f}' | '\u{3099}' | '\u{309a}') {
                return true;
            }
            let mut buf = [b'.'; 5];
            let len = c.encode_utf8(&mut buf[1..]).len();
            std::str::from_utf8(&buf[..=len])
                .unwrap()
                .escape_debug()
                .nth(3)
                .is_none()
        })
        .take(limit)
        .collect();
    (!out.is_empty()).then_some(out)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuthorityRefusal {
    pub reason: String,
    pub field: Option<String>,
    pub detail: Option<String>,
}
impl AuthorityRefusal {
    pub fn new(reason: impl Into<String>) -> Self {
        Self::with_context(reason, None, None)
    }
    pub fn with_context(
        reason: impl Into<String>,
        field: Option<&str>,
        detail: Option<&str>,
    ) -> Self {
        Self {
            reason: reason.into(),
            field: one_line(field, 80),
            detail: one_line(detail, 160),
        }
    }
}
impl Display for AuthorityRefusal {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.write_str(&self.reason)
    }
}
impl std::error::Error for AuthorityRefusal {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionConflictKind {
    CompressionBusy,
    CompressionInProgress,
    TurnLeaseLost,
    SessionWriteGuarded,
    HeldRowRewritten,
    PruneRowUnresolved,
    PruneRowStale,
    CooldownRestoreRefused,
    CompressionPublishRefused,
    SessionLedgered,
}

pub const MUTATION_GUARD_REFUSALS: [SessionConflictKind; 2] = [
    SessionConflictKind::TurnLeaseLost,
    SessionConflictKind::CompressionInProgress,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StoreFailure {
    TransientStoreError,
    PermanentStoreError,
    StoreUnavailable,
    StoreReplaced,
}
pub const STORE_FAILURES: [StoreFailure; 4] = [
    StoreFailure::TransientStoreError,
    StoreFailure::PermanentStoreError,
    StoreFailure::StoreUnavailable,
    StoreFailure::StoreReplaced,
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PersistenceError {
    NotFound {
        entity: String,
        entity_id: String,
    },
    SessionRowMissing(SessionId),
    Conflict {
        entity: String,
        entity_id: String,
    },
    SessionConflict {
        kind: SessionConflictKind,
        session_id: SessionId,
        message: Option<String>,
    },
    CompressionClosed {
        session_id: SessionId,
        tip: SessionId,
    },
    RewindRefused {
        session_id: SessionId,
        reason: RewindRefusalReason,
        message: Option<String>,
    },
    TransientStoreError {
        message: String,
        reason: Option<String>,
    },
    StoreContention {
        message: String,
        reason: Option<String>,
    },
    DiskFull(String),
    PermanentStoreError(String),
    CorruptStoreError(String),
    StoreQuarantined(String),
    MalformedSchema(String),
    SearchIndexCorrupt(String),
    DeclarativeDrift {
        detail: String,
        owned: bool,
    },
    StoreUnavailable(String),
    StoreReplaced(String),
    DeletedWalGeneration(String),
    ExportTooLarge {
        session_id: SessionId,
        message_count: u64,
        limit: u64,
    },
    CapabilityUnsupported(String),
    AuthorityRefusal(AuthorityRefusal),
    FenceStale {
        kind: StaleFenceKind,
        entity: String,
        entity_id: String,
    },
    UnknownExecution {
        entity: String,
        entity_id: String,
    },
    ProofRejected {
        entity: String,
        entity_id: String,
    },
    HandoffUnsettled {
        reason: String,
    },
    RetiredSessionError {
        session_id: SessionId,
        reason: String,
    },
}

impl From<AuthorityRefusal> for PersistenceError {
    fn from(v: AuthorityRefusal) -> Self {
        Self::AuthorityRefusal(v)
    }
}

impl PersistenceError {
    pub fn session_conflict(kind: SessionConflictKind, id: impl Into<SessionId>) -> Self {
        Self::SessionConflict {
            kind,
            session_id: id.into(),
            message: None,
        }
    }
    pub fn contention(message: impl Into<String>) -> Self {
        Self::StoreContention {
            message: message.into(),
            reason: Some("busy".into()),
        }
    }
    pub fn retired(id: impl Into<SessionId>) -> Self {
        Self::RetiredSessionError {
            session_id: id.into(),
            reason: "session_deleted".into(),
        }
    }
    pub fn cause(&self) -> &'static str {
        use SessionConflictKind::*;
        match self {
            Self::StoreContention { .. } => "locked",
            Self::SessionConflict {
                kind: CompressionBusy | CompressionInProgress,
                ..
            } => "compression",
            Self::CompressionClosed { .. } => "compression_closed",
            Self::SessionConflict {
                kind: TurnLeaseLost,
                ..
            } => "turn_lease",
            Self::CorruptStoreError(_) | Self::StoreQuarantined(_) | Self::MalformedSchema(_) => {
                "corrupt"
            }
            Self::SearchIndexCorrupt(_) => "fts_index",
            Self::StoreReplaced(_) => "replaced",
            Self::DeletedWalGeneration(_) => "deleted_wal",
            Self::TransientStoreError { .. } | Self::DiskFull(_) => "disk",
            Self::SessionRowMissing(_) => "session_row_missing",
            _ => "unknown",
        }
    }
    /// A settlement retry loop handles these families, never authority refusals.
    pub fn store_failure(&self) -> Option<StoreFailure> {
        Some(match self {
            Self::TransientStoreError { .. } | Self::StoreContention { .. } | Self::DiskFull(_) => {
                StoreFailure::TransientStoreError
            }
            Self::PermanentStoreError(_)
            | Self::CorruptStoreError(_)
            | Self::StoreQuarantined(_)
            | Self::MalformedSchema(_)
            | Self::SearchIndexCorrupt(_)
            | Self::DeclarativeDrift { .. } => StoreFailure::PermanentStoreError,
            Self::StoreUnavailable(_) => StoreFailure::StoreUnavailable,
            Self::StoreReplaced(_) | Self::DeletedWalGeneration(_) => StoreFailure::StoreReplaced,
            _ => return None,
        })
    }
    pub fn is_mutation_guard_refusal(&self) -> bool {
        matches!(self,Self::SessionConflict{kind,..} if MUTATION_GUARD_REFUSALS.contains(kind))
    }
    pub fn refusal_reason(&self) -> Option<&str> {
        match self {
            Self::AuthorityRefusal(e) => Some(&e.reason),
            Self::FenceStale { kind, .. } => Some(kind.as_str()),
            Self::UnknownExecution { .. } => Some("unknown_execution"),
            Self::ProofRejected { .. } => Some("permission_denied"),
            Self::HandoffUnsettled { reason } | Self::RetiredSessionError { reason, .. } => {
                Some(reason)
            }
            _ => None,
        }
    }
}

pub fn busy_refusal(error: &PersistenceError) -> AuthorityRefusal {
    let compression = matches!(
        error,
        PersistenceError::SessionConflict {
            kind: SessionConflictKind::CompressionInProgress,
            ..
        }
    );
    AuthorityRefusal::with_context("session_busy", compression.then_some("compression"), None)
}

impl Display for PersistenceError {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        use SessionConflictKind::*;
        match self{
            Self::NotFound{entity,entity_id}=>write!(f,"{entity} '{entity_id}' not found in scope"),
            Self::SessionRowMissing(id)=>write!(f,"FOREIGN KEY constraint failed: session '{id}' has no row"),
            Self::Conflict{entity,entity_id}=>write!(f,"conflicting concurrent state on {entity} '{entity_id}'"),
            Self::SessionConflict{kind,session_id:id,message}=>{
                if let Some(text)=message{return f.write_str(text)}
                match kind{
                    CompressionBusy=>write!(f,"Compression lease lost before publication: {id}"),
                    CompressionInProgress=>write!(f,"Session '{id}' is being compressed by another writer"),
                    TurnLeaseLost=>write!(f,"Session turn lease lost; refusing transcript write for '{id}'"),
                    SessionWriteGuarded=>write!(f,"session '{id}' (or a delegate child) has an active turn lease or compression lock"),
                    HeldRowRewritten=>write!(f,"a held row of session {id} was rewritten in place before the commit"),
                    PruneRowUnresolved=>write!(f,"a pruned message of session {id} is not rewritten in place"),
                    PruneRowStale=>write!(f,"a row of session {id} no longer holds the pruned message"),
                    CooldownRestoreRefused|CompressionPublishRefused=>write!(f,"conflicting concurrent state on session '{id}'"),
                    SessionLedgered=>write!(f,"{id} has gateway admission/worker history; not moved")
                }
            }
            Self::CompressionClosed{session_id,..}=>write!(f,"Session '{session_id}' is closed by compression; adopt its live continuation before appending messages"),
            Self::RewindRefused{reason,message,..}=>f.write_str(message.as_deref().unwrap_or_else(||reason.message())),
            Self::TransientStoreError{message,..}|Self::StoreContention{message,..}|Self::DiskFull(message)|Self::PermanentStoreError(message)|Self::CorruptStoreError(message)|Self::StoreQuarantined(message)|Self::MalformedSchema(message)|Self::SearchIndexCorrupt(message)|Self::DeclarativeDrift{detail:message,..}|Self::StoreUnavailable(message)|Self::StoreReplaced(message)|Self::DeletedWalGeneration(message)=>f.write_str(message),
            Self::ExportTooLarge{session_id,limit,..}=>write!(f,"Session '{session_id}' has more than {limit} exportable messages; the in-memory export limit was exceeded."),
            Self::CapabilityUnsupported(capability)=>write!(f,"backend does not support capability '{capability}'"),
            _=>f.write_str(self.refusal_reason().expect("authority refusal")),
        }
    }
}
impl std::error::Error for PersistenceError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::AuthorityRefusal(e) => Some(e),
            _ => None,
        }
    }
}
crate::native::records::labels! {
    StaleFenceKind {
        StaleEpoch => "stale_epoch",
        StaleGeneration => "stale_generation",
        RevisionConflict => "revision_conflict",
    }
}

crate::native::failure::named! {
    DiskFull: ["TransientStoreError", "PersistenceError", "Exception"],
    PermanentStoreError: ["PersistenceError", "Exception"],
    StoreQuarantined: ["CorruptStoreError", "PermanentStoreError", "PersistenceError", "Exception"],
    MalformedSchema: ["CorruptStoreError", "PermanentStoreError", "PersistenceError", "Exception"],
    StoreUnavailable: ["PersistenceError", "Exception"],
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_refusal_context() {
        assert_eq!(
            one_line(Some("e\u{301} は\u{309a}"), 5).as_deref(),
            Some("e\u{301} は\u{309a}")
        );
        let e = AuthorityRefusal::with_context(
            "bad",
            Some(" \n か\u{3099}  \t一\u{200b}二\0"),
            Some(&"界".repeat(500)),
        );
        assert_eq!(e.field.as_deref(), Some("か\u{3099} 一二"));
        assert_eq!(e.detail.as_ref().unwrap().chars().count(), 160);
        assert_eq!(e.to_string(), "bad");
        assert_eq!(one_line(Some(" \r\n\0"), 80), None);
        assert_eq!(one_line(Some(&"🙂".repeat(81)), 80), Some("🙂".repeat(80)));
    }
    #[test]
    fn guards_distinguish_compression_from_turn_lease() {
        let lost = PersistenceError::session_conflict(SessionConflictKind::TurnLeaseLost, "s");
        let compression =
            PersistenceError::session_conflict(SessionConflictKind::CompressionInProgress, "s");
        assert!(lost.is_mutation_guard_refusal() && compression.is_mutation_guard_refusal());
        assert_eq!(busy_refusal(&lost), AuthorityRefusal::new("session_busy"));
        assert_eq!(
            busy_refusal(&compression).field.as_deref(),
            Some("compression")
        );
        assert!(
            !PersistenceError::session_conflict(SessionConflictKind::CompressionBusy, "s")
                .is_mutation_guard_refusal()
        );
    }
    #[test]
    fn storage_failures_and_authority_refusals_are_disjoint() {
        use PersistenceError::*;
        for (e, cause) in [
            (PersistenceError::contention("busy"), "locked"),
            (DeletedWalGeneration("x".into()), "deleted_wal"),
            (SearchIndexCorrupt("index".into()), "fts_index"),
            (MalformedSchema("schema".into()), "corrupt"),
        ] {
            assert!(STORE_FAILURES.contains(&e.store_failure().unwrap()));
            assert!(PERSISTENCE_ERROR_CAUSES.contains(&e.cause()));
            assert_eq!(e.cause(), cause);
            assert_eq!(e.refusal_reason(), None);
        }
        let e = FenceStale {
            kind: StaleFenceKind::RevisionConflict,
            entity: "session".into(),
            entity_id: "s".into(),
        };
        assert_eq!(e.refusal_reason(), Some("revision_conflict"));
        assert_eq!(e.to_string(), "revision_conflict");
        assert_eq!(e.store_failure(), None);
        assert_eq!(
            PersistenceError::retired("s").to_string(),
            "session_deleted"
        );
    }
}
