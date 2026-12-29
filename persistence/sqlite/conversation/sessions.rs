use super::messages::{append_batch, read_resume};
use crate::{todo::TodoStore, Agent};
use rusqlite::{params, Connection, OpenFlags, OptionalExtension, TransactionBehavior};
use std::path::Path;

pub(crate) const APP_ID: i64 = 0x414d4154;
pub(crate) struct Store {
    db: Connection,
    id: String,
    revision: i64,
    saved: usize,
    physical: usize,
    pub phase: String,
}

fn err(e: rusqlite::Error) -> String {
    e.to_string()
}

impl Store {
    pub fn open(
        path: &Path,
        id: &str,
        create: bool,
        limit: usize,
    ) -> Result<(Self, Agent), String> {
        if id.trim().is_empty() || path.as_os_str().is_empty() || path == Path::new(":memory:") {
            return Err("expected database file and nonempty session ID".into());
        }
        let mut db = connect(path, create)?;
        let tx = db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(err)?;
        if create {
            // Only starting a conversation may recover an automatic archive.
            // Failed history validation rolls this change back.
            tx.execute(
                "UPDATE sessions SET archived=0,revision=revision+1,
                updated_at=CAST(strftime('%s','now') AS INTEGER) WHERE id=?1 AND archived=2",
                [id],
            )
            .map_err(err)?;
            tx.execute(
                "INSERT OR IGNORE INTO sessions(id,revision,phase,row_count,todos) VALUES(?1,0,'new',0,?2)",
                params![id, r#"{"revision":0,"todos":[]}"#],
            )
            .map_err(err)?;
        }
        let (revision, phase, saved, snapshot): (i64, String, usize, String) = tx
            .query_row(
                "SELECT revision,phase,row_count,todos FROM sessions WHERE id=?1 AND archived=0",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()
            .map_err(err)?
            .ok_or("session not found or archived")?;
        let history = read_resume(&tx, id, saved, limit)?;
        let todos = TodoStore::restore(
            &serde_json::from_str(&snapshot).map_err(|_| "invalid task snapshot")?,
        )?;
        tx.commit().map_err(err)?;
        Ok((
            Self {
                db,
                id: id.into(),
                revision,
                saved: history.len(),
                physical: saved,
                phase,
            },
            Agent {
                history,
                todos,
                ..Agent::default()
            },
        ))
    }

    /// Compare-and-swap protects against concurrent resume and stale writers.
    pub fn flush(&mut self, agent: &Agent, phase: &str) -> Result<(), String> {
        crate::persistence::core::io_guard::check_storage_io("flush session")?;
        let rows = agent.history.get(self.saved..).ok_or("history shortened")?;
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(err)?;
        let changed=tx.execute("UPDATE sessions SET revision=revision+1,updated_at=CAST(strftime('%s','now') AS INTEGER),phase=?1,row_count=?2,todos=?3 WHERE id=?4 AND revision=?5",
            params![phase,self.physical+rows.len(),agent.todos.snapshot().to_string(),self.id,self.revision]).map_err(err)?;
        if changed != 1 {
            return Err("session changed concurrently".into());
        }
        append_batch(&tx, &self.id, self.physical, rows)?;
        tx.commit().map_err(err)?;
        self.physical += rows.len();
        self.saved = agent.history.len();
        self.revision += 1;
        self.phase = phase.into();
        Ok(())
    }
}

pub(crate) fn connect(path: &Path, create: bool) -> Result<Connection, String> {
    crate::persistence::core::io_guard::check_storage_io("open database")?;
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE
        | OpenFlags::SQLITE_OPEN_NO_MUTEX
        | OpenFlags::SQLITE_OPEN_NOFOLLOW;
    if create {
        use std::fs::OpenOptions;
        let mut opts = OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        match opts.open(path) {
            Ok(_) => (),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => (),
            Err(e) => return Err(e.to_string()),
        }
    }
    let path = crate::amateras_constants::resolve_parent(path)?;
    let mut db = Connection::open_with_flags(path, flags).map_err(err)?;
    db.execute_batch("PRAGMA foreign_keys=ON; PRAGMA trusted_schema=OFF; PRAGMA synchronous=FULL;")
        .map_err(err)?;
    let tx = db
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(err)?;
    let app: i64 = tx
        .query_row("PRAGMA application_id", [], |row| row.get(0))
        .map_err(err)?;
    let version: i64 = tx
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .map_err(err)?;
    if app == 0
        && version == 0
        && create
        && tx
            .query_row("SELECT count(*) FROM sqlite_master", [], |row| {
                row.get::<_, i64>(0)
            })
            .map_err(err)?
            == 0
    {
        tx.pragma_update(None, "application_id", APP_ID)
            .map_err(err)?;
        tx.execute_batch("PRAGMA user_version=1;
                CREATE TABLE sessions(id TEXT PRIMARY KEY, revision INTEGER NOT NULL, phase TEXT NOT NULL,
                   row_count INTEGER NOT NULL, todos TEXT NOT NULL);
                CREATE TABLE messages(session_id TEXT NOT NULL REFERENCES sessions(id), seq INTEGER NOT NULL,
                   body TEXT NOT NULL, PRIMARY KEY(session_id,seq));").map_err(err)?;
    } else if app != APP_ID || !(1..=3).contains(&version) {
        return Err("unsupported Amateras session database".into());
    }

    if version < 2 {
        tx.execute_batch(
            "ALTER TABLE sessions ADD COLUMN updated_at INTEGER;
                ALTER TABLE sessions ADD COLUMN archived INTEGER NOT NULL DEFAULT 0;
                PRAGMA user_version=2;",
        )
        .map_err(err)?;
    }
    if version < 3 {
        tx.execute_batch(
            "ALTER TABLE sessions ADD COLUMN pinned INTEGER NOT NULL DEFAULT 0;
            CREATE TABLE state_meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);
            PRAGMA user_version=3;",
        )
        .map_err(err)?;
    }
    // Read only those markers this database actually declares. Known upstream
    // feature names are not evidence that this reader implements them.
    use crate::{
        persistence::sqlite::housekeeping::state_meta, session_rules::state_compat as compat,
    };
    let writer = state_meta::get(&tx, compat::WRITER_KEY).map_err(err)?;
    let source = compat::parse_writer_record(writer.as_deref().map(str::as_bytes), Some(version));
    let markers = state_meta::list_prefix(&tx, compat::FEATURE_MARKER_PREFIX).map_err(err)?;
    let declared = compat::declared_features(markers.iter().map(|(k, _)| k.as_str()));
    let reader = compat::release_for(3, Default::default());
    compat::require_compatible(compat::assess_state_compatibility(
        &declared,
        source.as_ref(),
        &reader,
    ))
    .map_err(|_| compat::REFUSAL_REASON.to_owned())?;
    super::_store::turn_clock::ensure_turn_clock_schema(&tx).map_err(err)?;
    super::super::authority::admissions::ensure_admission_schema(&tx).map_err(err)?;
    super::super::authority::bindings::ensure_binding_schema(&tx).map_err(err)?;
    super::super::authority::runtime::ensure_runtime_schema(&tx).map_err(err)?;
    super::super::gateway::routing::ensure_routing_schema(&tx).map_err(err)?;
    super::super::gateway::_delivery_ledger::ensure_obligations_table(&tx).map_err(err)?;
    super::lineage::ensure_lineage_schema(&tx).map_err(err)?;
    super::_store::usage::ensure_usage_schema(&tx).map_err(err)?;
    super::_store::search::ensure_search_schema(&tx).map_err(err)?;
    super::_store::reply_hold_rows::backfill_reply_holds(&tx, 256).map_err(err)?;
    tx.commit().map_err(err)?;
    Ok(db)
}

pub fn set_pinned(path: &Path, id: &str, pinned: bool) -> Result<(), String> {
    let db = connect(path, false)?;
    // Pinning is independent of turn state. A writer never overwrites this field.
    let changed = db
        .execute(
            "UPDATE sessions SET pinned=?2 WHERE id=?1 AND archived=0",
            params![id, pinned],
        )
        .map_err(err)?;
    if changed != 1 {
        return Err("session not found or archived".into());
    }
    Ok(())
}
