//! Resolve user-visible session names through the lineage tip and the live owner.
use super::{
    session_contract::{AuthorityRefusal, SessionActor, SessionRef, SessionResult},
    session_controls::invalid,
};
use crate::persistence::{
    conversation::{
        lineage::LineageRepository,
        sessions::{SearchSessionsOptions, SessionRepository, SessionWindow},
    },
    core::identity::SessionId,
    sqlite::conversation::_store::titles::sanitize_title,
};

fn missing() -> AuthorityRefusal {
    AuthorityRefusal::new("not_found")
}
fn storage() -> AuthorityRefusal {
    AuthorityRefusal::new("storage_unavailable")
}
pub fn validate_title(title: &str) -> SessionResult<String> {
    sanitize_title(Some(title))
        .map_err(|_| invalid())?
        .ok_or_else(invalid)
}
pub fn resolve_titled_session(
    sessions: &impl SessionRepository,
    lineage: &impl LineageRepository,
    actor: &SessionActor,
    name: &str,
    missing_ok: bool,
    mut resolve: impl FnMut(&SessionActor, &SessionId) -> SessionResult<SessionRef>,
) -> SessionResult<Option<SessionRef>> {
    if name.trim().is_empty() {
        return Err(invalid());
    }
    let sid = match sessions
        .get(SessionId(name.into()))
        .map_err(|_| storage())?
    {
        Some(row) => Some(row.session_id),
        None => sessions
            .resolve_by_title(name.into())
            .map_err(|_| storage())?,
    };
    let tip = match sid {
        Some(sid) => sessions
            .get(lineage.tip(sid).map_err(|_| storage())?)
            .map_err(|_| storage())?,
        None => None,
    };
    let Some(row) = tip else {
        return if missing_ok { Ok(None) } else { Err(missing()) };
    };
    resolve(actor, &row.session_id)
        .and_then(|target| {
            actor.require(&target, "session:read")?;
            Ok(Some(target))
        })
        .map_err(|err| {
            if err.reason == "permission_denied" {
                missing()
            } else {
                err
            }
        })
}
pub fn resolve_settled_title<T>(
    mut resolve: impl FnMut() -> SessionResult<T>,
    refresh_and_join: impl FnOnce() -> SessionResult<()>,
) -> SessionResult<T> {
    match resolve() {
        Err(e) if e.reason == "storage_unavailable" && e.field.as_deref() == Some("policy") => {
            refresh_and_join()?;
            resolve()
        }
        result => result,
    }
}
pub fn resolve_latest_session(
    sessions: &impl SessionRepository,
    lineage: &impl LineageRepository,
    actor: &SessionActor,
    family: &str,
    workspace: Option<&str>,
    mut resolve: impl FnMut(&SessionActor, &SessionId) -> SessionResult<SessionRef>,
) -> SessionResult<SessionRef> {
    if workspace == Some("") {
        return Err(invalid());
    }
    let sources: Vec<String> = match family {
        "cli" => vec!["cli", "oneshot", "local"],
        "tui" => vec!["tui", "local"],
        _ => return Err(invalid()),
    }
    .into_iter()
    .map(String::from)
    .collect();
    for scope in workspace.into_iter().map(Some).chain(std::iter::once(None)) {
        let rows = sessions
            .search_sessions(SearchSessionsOptions {
                sources: Some(sources.clone()),
                workspace_key: scope.map(String::from),
                local_created_sources: Some(vec![family.into()]),
                skip_launch_stubs: true,
                window: SessionWindow {
                    limit: Some(50),
                    offset: 0,
                },
            })
            .map_err(|_| storage())?;
        for row in rows {
            let tip = lineage.tip(row.session.session_id).map_err(|_| storage())?;
            match resolve(actor, &tip).and_then(|target| {
                actor.require(&target, "session:read")?;
                Ok(target)
            }) {
                Err(e)
                    if matches!(
                        e.reason.as_str(),
                        "permission_denied" | "not_found" | "profile_mismatch"
                    ) =>
                {
                    continue
                }
                result => return result,
            }
        }
    }
    Err(missing())
}
pub fn title_new_session(
    sessions: &impl SessionRepository,
    target: &SessionRef,
    title: &str,
) -> SessionResult<()> {
    let title = validate_title(title)?;
    match sessions.set_title(SessionId(target.session_id.clone()), Some(title)) {
        Ok(true) => Ok(()),
        Ok(false) => Err(missing()),
        Err(_) => Err(AuthorityRefusal::new("admission_conflict")),
    }
}

#[test]
fn title_resolution_retries_only_pending_policy_once() {
    assert_eq!(validate_title("  a\t b\u{200b} ").unwrap(), "a b");
    assert_eq!(validate_title("  ").unwrap_err().reason, "invalid_params");
    let mut calls = 0;
    let result = resolve_settled_title(
        || {
            calls += 1;
            if calls == 1 {
                Err(AuthorityRefusal::with_context(
                    "storage_unavailable",
                    Some("policy"),
                    None,
                ))
            } else {
                Ok("new")
            }
        },
        || Ok(()),
    );
    assert_eq!(result.unwrap(), "new");
    assert_eq!(calls, 2);
    assert_eq!(
        resolve_settled_title::<()>(|| Err(missing()), || panic!())
            .unwrap_err()
            .reason,
        "not_found"
    );
}
