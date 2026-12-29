use crate::persistence::{
    conversation::messages::{ResumeTooLarge, RewindTargetUnavailable},
    core::{
        errors::{PersistenceError, SessionConflictKind},
        identity::SessionId,
    },
};

#[derive(Debug)]
pub enum Refusal {
    Store(PersistenceError),
    Resume(ResumeTooLarge),
    Rewind(RewindTargetUnavailable),
}

pub fn refusals(session: &str, error: PersistenceError) -> Refusal {
    let error = match error {
        PersistenceError::AuthorityRefusal(r) if r.reason == "unknown_execution" => {
            PersistenceError::UnknownExecution {
                entity: "session".into(),
                entity_id: session.into(),
            }
        }
        other => other,
    };
    Refusal::Store(error)
}
pub fn session_conflict(
    session: &str,
    kind: SessionConflictKind,
    message: Option<String>,
) -> Refusal {
    Refusal::Store(PersistenceError::SessionConflict {
        kind,
        session_id: SessionId::from(session),
        message,
    })
}
pub fn compression_closed(session: &str, tip: Option<&str>) -> Refusal {
    Refusal::Store(PersistenceError::CompressionClosed {
        session_id: session.into(),
        tip: tip.unwrap_or(session).into(),
    })
}
