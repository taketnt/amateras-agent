use crate::persistence::conversation::lineage::LineageRepository;
use std::path::{Path, PathBuf};
pub fn profile_home(
    store: Option<&Path>,
    parent: Option<&Path>,
    database: Option<&Path>,
) -> Option<PathBuf> {
    store
        .or(parent)
        .or_else(|| database.and_then(Path::parent))
        .map(Path::to_owned)
}
pub fn durable_owner_id<R: LineageRepository>(
    session: &str,
    repository: &R,
    strict: bool,
) -> Result<String, R::Error> {
    if session.is_empty() {
        return Ok(String::new());
    }
    let lookup = || {
        let chain = repository.lineage(session.into())?;
        if let Some(root) = chain
            .first()
            .filter(|id| !id.0.is_empty() && id.0 != session)
        {
            return Ok(root.0.clone());
        }
        let root = repository.tool_rotation_root(session.into())?;
        Ok(if root.0.is_empty() {
            session.into()
        } else {
            root.0
        })
    };
    match lookup() {
        Err(_) if !strict => Ok(session.into()),
        other => other,
    }
}
/// A generation is allocated by the execution authority, never by tool arguments.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExecutionOwner {
    pub parent: String,
    pub generation: i64,
}
impl ExecutionOwner {
    pub fn new(parent: &str, generation: i64) -> Result<Self, String> {
        if parent.trim() != parent || parent.is_empty() || generation <= 0 {
            return Err("Missing execution owner".into());
        }
        Ok(Self {
            parent: parent.into(),
            generation,
        })
    }
    pub fn verify(&self, active: &Self) -> Result<(), String> {
        if self.generation <= 0 || self.parent.is_empty() || self != active {
            return Err("Stale execution generation".into());
        }
        Ok(())
    }
}
