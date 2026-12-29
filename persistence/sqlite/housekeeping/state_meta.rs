//! A repository borrows the connection opened for exactly one profile.
use crate::persistence::sqlite::_backend::translate;
use crate::persistence::{
    core::{errors::PersistenceError as Error, io_guard::check_storage_io},
    housekeeping::state_meta::{MetaKey, MetaKeys, StateMetaEntry, StateMetaRepository},
};
use rusqlite::{params, Connection, OptionalExtension, Transaction, TransactionBehavior};

fn replace(db: &Connection, key: &str, expected: &str, value: &str) -> rusqlite::Result<bool> {
    Ok(db.execute(
        "UPDATE state_meta SET value=?1 WHERE key=?2 AND value=?3",
        [value, key, expected],
    )? == 1)
}
pub struct SQLiteStateMetaRepository<'a> {
    db: &'a mut Connection,
    read_only: bool,
}
impl<'a> SQLiteStateMetaRepository<'a> {
    pub fn new(db: &'a mut Connection, read_only: bool) -> Self {
        Self { db, read_only }
    }
    fn check(&self, write: bool) -> Result<(), Error> {
        if write && self.read_only {
            return Err(Error::PermanentStoreError(
                "read-only state metadata".into(),
            ));
        }
        check_storage_io(if write {
            "write metadata"
        } else {
            "read metadata"
        })
        .map_err(Error::PermanentStoreError)
    }
}
impl StateMetaRepository for SQLiteStateMetaRepository<'_> {
    fn get(&self, key: MetaKey<'_>) -> Result<Option<String>, Error> {
        self.check(false)?;
        get(self.db, key.as_str()).map_err(translate)
    }
    fn get_many(&self, keys: &MetaKeys<'_>) -> Result<Vec<Option<String>>, Error> {
        self.check(false)?;
        // One statement and one snapshot, including repeated or unknown keys.
        let params = keys.as_slice().iter().map(|k| k.as_str());
        let rows = (0..keys.as_slice().len())
            .map(|i| format!("({i},?)"))
            .collect::<Vec<_>>()
            .join(",");
        let sql=format!("WITH requested(idx,k) AS (VALUES {rows}) SELECT value FROM requested LEFT JOIN state_meta ON state_meta.key=requested.k ORDER BY requested.idx");
        let mut q = self.db.prepare(&sql).map_err(translate)?;
        let result = q
            .query_map(rusqlite::params_from_iter(params), |row| row.get(0))
            .map_err(translate)?;
        result
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(translate)
    }
    fn set(&mut self, key: MetaKey<'_>, value: &str) -> Result<(), Error> {
        self.check(true)?;
        set(self.db, key.as_str(), value).map_err(translate)
    }
    fn replace(&mut self, key: MetaKey<'_>, expected: &str, value: &str) -> Result<bool, Error> {
        self.check(true)?;
        replace(self.db, key.as_str(), expected, value).map_err(translate)
    }
    fn set_at_admission_boundary(
        &mut self,
        key: MetaKey<'_>,
        encode: &dyn Fn(u64) -> String,
        expected: Option<&str>,
    ) -> Result<bool, Error> {
        self.check(true)?;
        let tx: Transaction<'_> = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(translate)?;
        let seq = tx
            .query_row(
                "SELECT COALESCE(MAX(seq),0) FROM session_admissions",
                [],
                |row| row.get(0),
            )
            .map_err(translate)?;
        let encoded = encode(seq);
        let written = if let Some(before) = expected {
            replace(&tx, key.as_str(), before, &encoded).map_err(translate)?
        } else {
            set(&tx, key.as_str(), &encoded).map_err(translate)?;
            true
        };
        tx.commit().map_err(translate)?;
        Ok(written)
    }
    fn list_prefix(&self, prefix: MetaKey<'_>) -> Result<Vec<StateMetaEntry>, Error> {
        self.check(false)?;
        let mut q=self.db.prepare("SELECT key,value FROM state_meta WHERE substr(key,1,length(?1)) = ?1 COLLATE NOCASE ORDER BY rowid").map_err(translate)?;
        let rows = q
            .query_map(params![prefix.as_str()], |row| {
                Ok(StateMetaEntry {
                    key: row.get(0)?,
                    value: row.get(1)?,
                })
            })
            .map_err(translate)?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .map_err(translate)
    }
}

pub(crate) fn get(db: &Connection, key: &str) -> rusqlite::Result<Option<String>> {
    db.query_row("SELECT value FROM state_meta WHERE key=?1", [key], |row| {
        row.get(0)
    })
    .optional()
}
pub(crate) fn set(db: &Connection, key: &str, value: &str) -> rusqlite::Result<()> {
    db.execute("INSERT INTO state_meta(key,value) VALUES(?1,?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value",[key,value])?;
    Ok(())
}

pub(crate) fn list_prefix(
    tx: &Transaction<'_>,
    prefix: &str,
) -> rusqlite::Result<Vec<(String, String)>> {
    if prefix.is_empty() {
        return Err(rusqlite::Error::InvalidParameterName("empty prefix".into()));
    }
    let mut stmt=tx.prepare("SELECT key,value FROM state_meta WHERE substr(key,1,length(?1))=?1 COLLATE NOCASE ORDER BY rowid")?;
    let rows = stmt.query_map([prefix], |row| Ok((row.get(0)?, row.get(1)?)))?;
    rows.collect()
}
