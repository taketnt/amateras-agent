//! Lazy profile bindings to local Amateras databases. Merely binding a scope
//! does not open, create, upgrade, or repair any file.
use super::{
    conversation::sessions::{connect, APP_ID},
    housekeeping::{
        profile_identity::SQLiteProfileIdentityRepository, state_meta::SQLiteStateMetaRepository,
    },
};
use crate::persistence::core::{
    context::ProfileScope, errors::PersistenceError as Error, io_guard::check_storage_io,
};
use rusqlite::{Connection, ErrorCode, OpenFlags};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Mutex,
    time::Duration,
};

/// Names defined by the upstream repository contract, not a feature claim.
pub const CAPABILITY_ATTRIBUTES: &[&str] = &[
    "sessions",
    "messages",
    "lineage",
    "search",
    "usage",
    "usage_analytics",
    "admissions",
    "runtime",
    "bindings",
    "coordination",
    "worker_executions",
    "maintenance",
    "state_meta",
    "profile_identity",
    "routing",
    "hosted_rooms",
    "hosted_room_peers",
    "hosted_room_replicas",
    "hosted_room_driver",
    "hosted_room_policy",
    "hosted_room_attachments",
    "health",
];

pub(crate) fn translate(err: rusqlite::Error) -> Error {
    let message = err.to_string();
    match err.sqlite_error_code() {
        Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked) => Error::contention(message),
        Some(ErrorCode::DiskFull) => Error::DiskFull(message),
        Some(ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase) => {
            Error::CorruptStoreError(message)
        }
        _ => Error::PermanentStoreError(message),
    }
}
struct Binding {
    path: PathBuf,
    connection: Mutex<Option<Connection>>,
}

pub struct SQLiteBackend {
    stores: HashMap<String, Binding>,
    read_only: bool,
    read_patience: Option<Duration>,
    closed: bool,
}
impl SQLiteBackend {
    pub fn new(
        stores: HashMap<String, PathBuf>,
        read_only: bool,
        read_patience: Option<Duration>,
    ) -> Self {
        let stores = stores
            .into_iter()
            .map(|(k, path)| {
                (
                    k,
                    Binding {
                        path,
                        connection: Mutex::new(None),
                    },
                )
            })
            .collect();
        Self {
            stores,
            read_only,
            read_patience,
            closed: false,
        }
    }
    pub fn open(&self, scope: &ProfileScope) -> Result<SQLiteStore<'_>, Error> {
        if self.closed {
            return Err(Error::StoreUnavailable(
                "SQLite backend used after close".into(),
            ));
        }
        let binding = self
            .stores
            .get(scope.amateras_home_key())
            .ok_or_else(|| Error::StoreUnavailable("unknown profile".into()))?;
        Ok(SQLiteStore {
            binding,
            scope: scope.clone(),
            read_only: self.read_only,
            read_patience: self.read_patience,
        })
    }
    /// An exclusive borrow prevents any store from outliving its generation.
    pub fn reopen(&mut self) -> Result<(), Error> {
        if self.closed {
            return Err(Error::StoreUnavailable(
                "SQLite backend used after close".into(),
            ));
        }
        for b in self.stores.values_mut() {
            b.connection = Mutex::new(None)
        }
        Ok(())
    }
    pub fn close(&mut self) {
        self.stores.clear();
        self.closed = true;
    }
}

pub struct SQLiteStore<'a> {
    binding: &'a Binding,
    scope: ProfileScope,
    read_only: bool,
    read_patience: Option<Duration>,
}
impl SQLiteStore<'_> {
    pub fn scope(&self) -> &ProfileScope {
        &self.scope
    }
    pub fn store_path(&self) -> &Path {
        &self.binding.path
    }
    pub fn read_only(&self) -> bool {
        self.read_only
    }
    pub fn serves_same_store(&self, other: &SQLiteStore<'_>) -> bool {
        std::ptr::eq(self.binding, other.binding)
    }
    fn open_connection(&self) -> Result<Connection, Error> {
        let path = self.store_path();
        if !path.is_absolute() {
            return Err(Error::PermanentStoreError(
                "expected absolute database path".into(),
            ));
        }
        if !self.read_only {
            return connect(path, true).map_err(Error::PermanentStoreError);
        }
        let path =
            crate::amateras_constants::resolve_parent(path).map_err(Error::PermanentStoreError)?;
        let db = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_ONLY
                | OpenFlags::SQLITE_OPEN_NOFOLLOW
                | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .map_err(translate)?;
        if let Some(wait) = self.read_patience {
            if wait.as_millis() > i32::MAX as u128 {
                return Err(Error::PermanentStoreError(
                    "read patience exceeds SQLite limit".into(),
                ));
            }
            db.busy_timeout(wait).map_err(translate)?;
        }
        db.execute_batch("PRAGMA trusted_schema=OFF;PRAGMA query_only=ON;")
            .map_err(translate)?;
        let app: i64 = db
            .query_row("PRAGMA application_id", [], |r| r.get(0))
            .map_err(translate)?;
        let version: i64 = db
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .map_err(translate)?;
        if app != APP_ID || version != 3 {
            return Err(Error::MalformedSchema(
                "unsupported Amateras session database".into(),
            ));
        }
        Ok(db)
    }
    fn with_db<T, E: From<Error>>(
        &self,
        f: impl FnOnce(&mut Connection) -> Result<T, E>,
    ) -> Result<T, E> {
        check_storage_io("access profile database").map_err(Error::PermanentStoreError)?;
        // Reentrant attempts must fail rather than deadlock inside a repository callback.
        let mut slot = self
            .binding
            .connection
            .try_lock()
            .map_err(|_| Error::contention("profile storage in use"))?;
        if slot.is_none() {
            *slot = Some(self.open_connection()?)
        }
        f(slot.as_mut().expect("opened connection"))
    }
    pub fn health(&self) -> super::services::SQLiteStorageHealth {
        super::services::SQLiteStorageHealth(self.store_path().to_owned())
    }
    pub fn plan_rewind(
        &self,
        sid: &str,
        ordinal: isize,
    ) -> Result<super::conversation::_store::rewind::RewindPlan, Error> {
        self.with_db(|db| {
            super::conversation::_store::rewind::plan_user_turn_rewind(db, sid, ordinal, false)
                .map_err(translate)
        })
    }
    pub fn apply_rewind(
        &self,
        plan: super::conversation::_store::rewind::RewindPlan,
    ) -> Result<super::conversation::_store::rewind::RewindOutcome, Error> {
        if self.read_only {
            return Err(Error::PermanentStoreError("read-only session".into()));
        }
        self.with_db(|db| {
            super::conversation::_store::rewind::rewind_user_turn(db, plan).map_err(translate)
        })
    }
    pub fn search_messages(
        &self,
        query: &str,
        options: &crate::persistence::conversation::search::SearchMessagesOptions,
    ) -> Result<Vec<crate::persistence::conversation::search::SearchHit>, Error> {
        self.with_db(|db| {
            super::conversation::_store::search::search_messages(db, query, options)
                .map_err(translate)
        })
    }
    pub fn transcript_page(
        &self,
        sid: &str,
        read: &crate::persistence::conversation::messages::TranscriptRead,
    ) -> Result<super::conversation::_store::transcript_paging::TranscriptPage, Error> {
        self.with_db(|db| {
            super::conversation::_store::transcript_paging::get_messages_page(db, sid, read)
                .map_err(translate)
        })
    }
    pub fn gateway_sessions(
        &self,
        platform: Option<&str>,
        active: bool,
    ) -> Result<Vec<serde_json::Value>, Error> {
        self.with_db(|db| {
            super::conversation::_store::gateway::list_gateway_sessions(db, platform, active)
                .map_err(translate)
        })
    }
    pub fn workers<T>(
        &self,
        operation: impl FnOnce(
            &mut super::workers::executions::SQLiteWorkerExecutionRepository<'_>,
        ) -> super::workers::_receipt::WorkerResult<T>,
    ) -> Result<T, Error> {
        use super::workers::_receipt::WorkerError;
        if self.read_only {
            return Err(Error::PermanentStoreError("read-only worker store".into()));
        }
        self.with_db(|db| {
            operation(&mut super::workers::executions::SQLiteWorkerExecutionRepository::new(db))
                .map_err(|err| match err {
                    WorkerError::Refusal(reason) => Error::AuthorityRefusal(reason),
                    WorkerError::Database(err) => translate(err),
                    WorkerError::Json(err) => Error::CorruptStoreError(err.to_string()),
                    WorkerError::CooldownRestoreRefused(reason) => {
                        Error::PermanentStoreError(reason)
                    }
                    WorkerError::Unavailable(reason) => Error::StoreUnavailable(reason.to_owned()),
                })
        })
    }
    pub fn ready(&self) -> Result<(), Error> {
        self.with_db(|_| Ok(()))
    }
    pub fn state_meta<T>(
        &self,
        operation: impl FnOnce(&mut SQLiteStateMetaRepository<'_>) -> Result<T, Error>,
    ) -> Result<T, Error> {
        self.with_db(|db| operation(&mut SQLiteStateMetaRepository::new(db, self.read_only)))
    }
    pub fn profile_identity<T, E: From<Error>>(
        &self,
        operation: impl FnOnce(&mut SQLiteProfileIdentityRepository<'_>) -> Result<T, E>,
    ) -> Result<T, E> {
        self.with_db(|db| {
            operation(&mut SQLiteProfileIdentityRepository::new(
                db,
                &self.scope,
                self.read_only,
            ))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::persistence::housekeeping::state_meta::{MetaKey, StateMetaRepository};
    use std::fs;
    #[test]
    fn lazy_scope_reopen_and_read_only() {
        let folder = std::env::temp_dir().join(format!("amateras-store-{}", std::process::id()));
        fs::create_dir(&folder).unwrap();
        let path = folder.join("state.db");
        let scope = ProfileScope::new(&folder, "main").unwrap();
        let stores = HashMap::from([(scope.amateras_home_key().to_owned(), path.clone())]);
        let mut writer = SQLiteBackend::new(stores.clone(), false, None);
        let mut reader = SQLiteBackend::new(stores, true, Some(Duration::ZERO));
        let key = MetaKey::new("scope").unwrap();
        let view = reader.open(&scope).unwrap();
        assert!(!path.exists());
        assert!(view.ready().is_err());
        assert!(!path.exists());
        let store = writer.open(&scope).unwrap();
        assert!(store.serves_same_store(&writer.open(&scope).unwrap()));
        assert!(!store.serves_same_store(&view));
        assert!(writer
            .open(&ProfileScope::new(&folder.join("other"), "main").unwrap())
            .is_err());
        store.state_meta(|r| r.set(key, "one")).unwrap();
        assert!(store.state_meta(|_| store.ready()).is_err());
        writer.reopen().unwrap();
        assert_eq!(
            view.state_meta(|r| r.get(key)).unwrap().as_deref(),
            Some("one")
        );
        assert!(view.state_meta(|r| r.set(key, "two")).is_err());
        reader.close();
        assert_eq!(
            writer
                .open(&scope)
                .unwrap()
                .state_meta(|r| r.get(key))
                .unwrap()
                .as_deref(),
            Some("one")
        );
        writer.close();
        assert!(writer.open(&scope).is_err());
        assert!(writer.reopen().is_err());
        fs::remove_dir_all(folder).unwrap();
    }
}
