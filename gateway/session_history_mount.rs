//! Read-only views of stored, non-local conversations. Reauthorize each read.
use crate::{
    persistence::{
        authority::vocabulary::LEGACY_LOCAL_SOURCES,
        conversation::lineage::LineageRepository,
        core::identity::SessionId,
        sqlite::{
            authority::{
                _binding_api::api_binding, _binding_history::history_binding,
                _runtime_guards::delete_footprint,
            },
            conversation::lineage::SQLiteLineageRepository,
        },
    },
    session_rules::legacy_local::{binding_names, same_owner, OwnerRule},
};
use rusqlite::{Connection, OptionalExtension};
const PREFIX: &str = "history:";
pub struct Reader<'a> {
    pub subject: &'a str,
    pub owner_rule: Option<&'a OwnerRule>,
    pub operator: bool,
    /// True only on an exact actor match against the server's trusted native transport registry.
    pub native_registered: bool,
    pub profile: &'a str,
}
pub struct HistoryMount {
    session: String,
    profile: String,
}
impl HistoryMount {
    pub fn route(&self) -> String {
        format!("{PREFIX}{}", self.session)
    }
    pub fn session_id(&self) -> &str {
        &self.session
    }
}
pub fn is_history_mount(route: &str, has_source: bool) -> bool {
    !has_source && route.starts_with(PREFIX)
}
fn reader(db: &Connection, actor: &Reader<'_>, sid: &str) -> Result<bool, &'static str> {
    if actor.subject.is_empty() || sid.trim().is_empty() {
        return Ok(false);
    }
    let row = db
        .query_row(
            "SELECT source,profile_name FROM sessions WHERE id=?1",
            [sid],
            |r| {
                Ok((
                    r.get::<_, Option<String>>(0)?,
                    r.get::<_, Option<String>>(1)?,
                ))
            },
        )
        .optional()
        .map_err(|_| "storage_unavailable")?;
    let Some((source, profile)) = row else {
        return Ok(false);
    };
    let source = source.as_deref().unwrap_or_default();
    let expected = if actor.profile.is_empty() {
        "default"
    } else {
        actor.profile
    };
    if source == "local"
        || LEGACY_LOCAL_SOURCES.contains(&source)
        || profile
            .as_deref()
            .is_some_and(|p| !p.is_empty() && p != expected)
    {
        return Ok(false);
    }
    let allowed = match history_binding(db, sid).map_err(|_| "storage_unavailable")? {
        Some(saved) => binding_names(&saved, actor.subject, actor.owner_rule),
        None => actor.operator || actor.native_registered,
    };
    Ok(allowed && matches!(api_binding(db, sid), Ok(None)))
}
pub fn mount_history(
    db: &Connection,
    actor: &Reader<'_>,
    sid: &str,
    admission_open: bool,
) -> Result<Option<HistoryMount>, &'static str> {
    let tx = db
        .unchecked_transaction()
        .map_err(|_| "storage_unavailable")?;
    if !reader(&tx, actor, sid)? {
        return Ok(None);
    }
    if !admission_open {
        return Err("runtime_draining");
    }
    Ok(Some(HistoryMount {
        session: sid.into(),
        profile: actor.profile.into(),
    }))
}
pub fn require_history_access(
    db: &Connection,
    actor: &Reader<'_>,
    mount: &HistoryMount,
    capability: &str,
) -> Result<(), &'static str> {
    if actor.profile != mount.profile || !reader(db, actor, &mount.session)? {
        return Err("not_found");
    }
    if capability != "session:read" {
        return Err("session_read_only");
    }
    Ok(())
}
/// Resolve the binding and read rows in one SQLite snapshot.
pub fn read_history<T>(
    db: &Connection,
    actor: &Reader<'_>,
    mount: &HistoryMount,
    read: impl FnOnce(&Connection, &str) -> rusqlite::Result<T>,
) -> Result<T, &'static str> {
    let tx = db
        .unchecked_transaction()
        .map_err(|_| "storage_unavailable")?;
    require_history_access(&tx, actor, mount, "session:read")?;
    read(&tx, &mount.session).map_err(|_| "storage_unavailable")
}
/// Structural check only. This does not grant permission to delete a conversation.
pub fn require_history_leaf(
    db: &Connection,
    actor: &Reader<'_>,
    mount: &HistoryMount,
) -> Result<(), &'static str> {
    let tx = db
        .unchecked_transaction()
        .map_err(|_| "storage_unavailable")?;
    require_history_access(&tx, actor, mount, "session:read")?;
    let chain = SQLiteLineageRepository::new(&tx)
        .lineage(SessionId(mount.session.clone()))
        .map_err(|_| "storage_unavailable")?;
    let footprint = delete_footprint(&tx, &mount.session, &|a, b| {
        same_owner(a, b, actor.owner_rule)
    })
    .map_err(|_| "storage_unavailable")?;
    if !footprint
        .targets
        .iter()
        .chain(&footprint.children)
        .all(|id| chain.contains(id))
    {
        return Err("session_has_children");
    }
    Ok(())
}
