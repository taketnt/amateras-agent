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
        .map(|p| {
            if p.as_os_str().is_empty() {
                PathBuf::from(".")
            } else {
                p.to_owned()
            }
        })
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

#[test]
fn database_without_parent_uses_current_directory() {
    assert_eq!(
        profile_home(None, None, Some(Path::new("state.db"))),
        Some(PathBuf::from("."))
    );
}

#[test]
fn sqlite_owner_follows_compression_and_tool_rotation() {
    use crate::persistence::sqlite::conversation::lineage::SQLiteLineageRepository;
    let db = rusqlite::Connection::open_in_memory().unwrap();
    let repo = SQLiteLineageRepository::new(&db);
    assert_eq!(durable_owner_id("", &repo, true).unwrap(), "");
    assert!(durable_owner_id("missing", &repo, true).is_err());
    assert_eq!(
        durable_owner_id("missing", &repo, false).unwrap(),
        "missing"
    );
    db.execute_batch("CREATE TABLE sessions(id TEXT PRIMARY KEY,parent_session_id TEXT,source TEXT,created_source TEXT,model_config TEXT,end_reason TEXT,started_at REAL);
    INSERT INTO sessions VALUES ('root',NULL,'cli',NULL,NULL,'compression',1),('child','root','cli',NULL,NULL,NULL,2),('tool1',NULL,'tool',NULL,NULL,'compression',3),('tool2','tool1','tool',NULL,NULL,NULL,4);").unwrap();
    for (session, owner) in [
        ("child", "root"),
        ("tool2", "tool1"),
        ("missing", "missing"),
    ] {
        assert_eq!(durable_owner_id(session, &repo, true).unwrap(), owner);
    }
    let store = Path::new("store");
    let parent = Path::new("parent");
    assert_eq!(
        profile_home(Some(store), Some(parent), None).as_deref(),
        Some(store)
    );
    assert_eq!(
        profile_home(None, Some(parent), None).as_deref(),
        Some(parent)
    );
    assert_eq!(profile_home(None, None, None), None);
}
