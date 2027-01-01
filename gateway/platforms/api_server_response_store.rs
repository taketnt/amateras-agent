//! SQLite response and idempotency storage. Use one protected database per authority.
use super::api_server_response_identity::durable_response_id;
use crate::session_rules::results::without_live_turn_keys;
use rusqlite::{params, Connection, Error, OptionalExtension, Result, TransactionBehavior};
use serde_json::Value;
use std::{
    sync::Mutex,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
pub const MAX_STORED_RESPONSES: usize = 100;
pub const IDENTITY_RETENTION_FACTOR: usize = 10;
pub struct ResponseStore {
    db: Mutex<Connection>,
    max_size: i64,
    max_identities: i64,
}
fn now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64()
}
fn forget(db: &Connection, key: &str) -> Result<()> {
    db.execute(
        "DELETE FROM response_admissions WHERE request_key=?1",
        [key],
    )?;
    db.execute(
        "DELETE FROM response_output_order WHERE request_key=?1",
        [key],
    )?;
    db.execute("DELETE FROM responses WHERE response_id=?1", [key])?;
    db.execute("DELETE FROM response_keys WHERE request_key=?1", [key])?;
    Ok(())
}
fn item_index(db: &Connection, key: &str, item: &str) -> Result<i64> {
    db.execute("INSERT OR IGNORE INTO response_output_order(request_key,item_id,output_index)
        SELECT ?1,?2,coalesce(max(output_index)+1,0) FROM response_output_order WHERE request_key=?1",params![key,item])?;
    db.query_row(
        "SELECT output_index FROM response_output_order WHERE request_key=? AND item_id=?",
        params![key, item],
        |r| r.get(0),
    )
}
impl ResponseStore {
    pub fn open() -> std::result::Result<Self, String> {
        let path = crate::amateras_constants::state_db(true)?.with_file_name("response_store.db");
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        if let Err(e) = opts.open(&path) {
            if e.kind() != std::io::ErrorKind::AlreadyExists {
                return Err(e.to_string());
            }
        }
        for suffix in ["", "-wal", "-shm", "-journal"] {
            let mut name = path.as_os_str().to_owned();
            name.push(suffix);
            let meta = match std::fs::symlink_metadata(name) {
                Ok(m) => m,
                Err(e) if !suffix.is_empty() && e.kind() == std::io::ErrorKind::NotFound => {
                    continue
                }
                Err(e) => return Err(e.to_string()),
            };
            if !meta.is_file() {
                return Err("unsafe response store".into());
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                if meta.mode() & 0o077 != 0 || meta.nlink() != 1 {
                    return Err("response store must be private".into());
                }
            }
        }
        use rusqlite::OpenFlags;
        let db = Connection::open_with_flags(
            crate::amateras_constants::resolve_parent(&path)?,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )
        .map_err(|e| e.to_string())?;
        db.execute_batch("PRAGMA trusted_schema=OFF; PRAGMA synchronous=FULL;")
            .map_err(|e| e.to_string())?;
        Self::from_connection(db, MAX_STORED_RESPONSES, None).map_err(|e| e.to_string())
    }
    pub fn from_connection(
        db: Connection,
        max_size: usize,
        max_identities: Option<usize>,
    ) -> Result<Self> {
        db.busy_timeout(Duration::from_secs(2))?;
        let store = Self {
            db: Mutex::new(db),
            max_size: i64::try_from(max_size).map_err(|_| Error::InvalidQuery)?,
            max_identities: i64::try_from(
                max_identities
                    .filter(|n| *n != 0)
                    .unwrap_or(max_size.saturating_mul(IDENTITY_RETENTION_FACTOR)),
            )
            .map_err(|_| Error::InvalidQuery)?,
        };
        store.write(|db|{
            db.execute_batch("CREATE TABLE IF NOT EXISTS responses(response_id TEXT PRIMARY KEY,data TEXT NOT NULL,accessed_at REAL NOT NULL);
                CREATE TABLE IF NOT EXISTS conversations(name TEXT PRIMARY KEY,response_id TEXT NOT NULL);
                CREATE TABLE IF NOT EXISTS response_keys(request_key TEXT PRIMARY KEY,fingerprint TEXT NOT NULL,created_at INTEGER NOT NULL);
                CREATE TABLE IF NOT EXISTS response_admissions(request_key TEXT PRIMARY KEY,admission_id TEXT NOT NULL);
                CREATE TABLE IF NOT EXISTS response_output_order(request_key TEXT NOT NULL,item_id TEXT NOT NULL,output_index INTEGER NOT NULL,
                PRIMARY KEY(request_key,item_id),UNIQUE(request_key,output_index));")?;
            for (column,ty) in [("model_json","TEXT"),("settled_at","REAL"),("response_id","TEXT")]{
                let exists:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM pragma_table_info('response_keys') WHERE name=?)",[column],|r|r.get(0))?;
                if !exists{db.execute_batch(&format!("ALTER TABLE response_keys ADD COLUMN {column} {ty}"))?}
            }
            db.execute_batch("CREATE INDEX IF NOT EXISTS response_keys_settled ON response_keys(settled_at);
                CREATE INDEX IF NOT EXISTS response_keys_response ON response_keys(response_id);")?;
            Self::mark_settled(db)?;
            store.evict(db)
        })?;
        Ok(store)
    }
    fn read<T>(&self, op: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        let db = self.db.lock().map_err(|_| Error::InvalidQuery)?;
        op(&db)
    }
    fn write<T>(&self, op: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        let mut db = self.db.lock().map_err(|_| Error::InvalidQuery)?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let result = op(&tx)?;
        tx.commit()?;
        Ok(result)
    }
    fn mark_settled(db: &Connection) -> Result<()> {
        db.execute("UPDATE response_keys SET settled_at=?1,response_id=(SELECT json_extract(CASE WHEN json_valid(data) THEN data END,'$.response.id')
            FROM responses WHERE responses.response_id=request_key) WHERE settled_at IS NULL AND EXISTS
            (SELECT 1 FROM responses WHERE responses.response_id=request_key AND json_extract(CASE WHEN json_valid(data) THEN data END,'$.response') IS NOT NULL)",[now()])?;
        Ok(())
    }
    pub fn settle_terminal_admissions(&self, ids: &[String]) -> Result<()> {
        self.write(|db|{
            let mut lookup=db.prepare("SELECT request_key FROM response_admissions WHERE admission_id=?")?;
            for id in ids{
                for item in lookup.query_map([id],|r|r.get::<_,String>(0))?{
                    let key=item?;
                    db.execute("UPDATE response_keys SET settled_at=?1,response_id=coalesce(response_id,?2) WHERE request_key=?3 AND settled_at IS NULL",
                        params![now(),durable_response_id(&key),key])?;
                }
            }
            self.evict(db)
        })
    }
    fn evict(&self, db: &Connection) -> Result<()> {
        db.execute("DELETE FROM conversations WHERE response_id IN (SELECT response_id FROM responses ORDER BY accessed_at DESC,rowid DESC LIMIT -1 OFFSET ?)",[self.max_size])?;
        db.execute("DELETE FROM responses WHERE response_id IN (SELECT response_id FROM responses ORDER BY accessed_at DESC,rowid DESC LIMIT -1 OFFSET ?)",[self.max_size])?;
        let mut stmt=db.prepare("SELECT request_key FROM response_keys WHERE settled_at IS NOT NULL ORDER BY settled_at DESC,rowid DESC LIMIT -1 OFFSET ?")?;
        let keys = stmt
            .query_map([self.max_identities], |r| r.get::<_, String>(0))?
            .collect::<Result<Vec<_>>>()?;
        for key in keys {
            forget(db, &key)?
        }
        Ok(())
    }
    pub fn get(&self, id: &str) -> Result<Option<Value>> {
        self.write(|db| {
            let raw: Option<String> = db
                .query_row(
                    "SELECT data FROM responses WHERE response_id=?",
                    [id],
                    |r| r.get(0),
                )
                .optional()?;
            let Some(raw) = raw else { return Ok(None) };
            match serde_json::from_str(&raw) {
                Ok(value) => {
                    db.execute(
                        "UPDATE responses SET accessed_at=? WHERE response_id=?",
                        params![now(), id],
                    )?;
                    Ok(Some(value))
                }
                Err(_) => {
                    db.execute("DELETE FROM responses WHERE response_id=?", [id])?;
                    Ok(None)
                }
            }
        })
    }
    pub fn put(&self, id: &str, data: &Value) -> Result<()> {
        let mut data = data.clone();
        for (_, v) in data.as_object_mut().ok_or(Error::InvalidQuery)? {
            if let Some(items) = v.as_array() {
                *v = Value::Array(without_live_turn_keys(items))
            }
        }
        self.write(|db| {
            let insert = if id.starts_with("idem:") {
                "INSERT OR IGNORE"
            } else {
                "INSERT OR REPLACE"
            };
            db.execute(
                &format!("{insert} INTO responses(response_id,data,accessed_at) VALUES (?,?,?)"),
                params![id, data.to_string(), now()],
            )?;
            if id.starts_with("idem:") {
                Self::mark_settled(db)?
            }
            self.evict(db)
        })
    }
    pub fn bind_request_key(&self, key: &str, fingerprint: &str, model: &Value) -> Result<bool> {
        self.write(|db|{
            db.execute("INSERT OR IGNORE INTO response_keys(request_key,fingerprint,created_at,model_json) VALUES (?,?,?,?)",
                params![key,fingerprint,now() as i64,model.to_string()])?;
            db.query_row("SELECT fingerprint=?1 FROM response_keys WHERE request_key=?2",params![fingerprint,key],|r|r.get(0))
        })
    }
    pub fn request_key_matches(&self, key: &str, fp: &str) -> Result<bool> {
        self.read(|db|db.query_row("SELECT NOT EXISTS(SELECT 1 FROM response_keys WHERE request_key=? AND fingerprint<>?)",params![key,fp],|r|r.get(0)))
    }
    pub fn request_created_at(&self, key: &str) -> Result<Option<i64>> {
        self.read(|db| {
            db.query_row(
                "SELECT created_at FROM response_keys WHERE request_key=?",
                [key],
                |r| r.get(0),
            )
            .optional()
        })
    }
    pub fn request_model(&self, key: &str, fallback: &Value) -> Result<Value> {
        self.write(|db| {
            db.execute(
                "UPDATE response_keys SET model_json=? WHERE request_key=? AND model_json IS NULL",
                params![fallback.to_string(), key],
            )?;
            let raw: Option<String> = db
                .query_row(
                    "SELECT model_json FROM response_keys WHERE request_key=?",
                    [key],
                    |r| r.get(0),
                )
                .optional()?;
            match raw {
                Some(s) => serde_json::from_str(&s).map_err(|_| Error::InvalidQuery),
                None => Ok(fallback.clone()),
            }
        })
    }
    pub fn output_index(&self, key: &str, id: &str) -> Result<i64> {
        self.write(|db| item_index(db, key, id))
    }
    pub fn order_output(&self, key: &str, items: &[Value]) -> Result<Vec<Value>> {
        self.write(|db| {
            let mut rows = Vec::new();
            for v in items {
                rows.push((
                    item_index(db, key, v["id"].as_str().ok_or(Error::InvalidQuery)?)?,
                    v.clone(),
                ))
            }
            rows.sort_by_key(|(index, _)| *index);
            Ok(rows.into_iter().map(|(_, v)| v).collect())
        })
    }
    pub fn request_admission(&self, key: &str) -> Result<Option<String>> {
        self.read(|db| {
            db.query_row(
                "SELECT admission_id FROM response_admissions WHERE request_key=?",
                [key],
                |r| r.get(0),
            )
            .optional()
        })
    }
    pub fn bind_request_admission(&self, key: &str, id: &str) -> Result<()> {
        self.write(|db|{
            db.execute("INSERT OR IGNORE INTO response_admissions(request_key,admission_id) SELECT ?1,?2 WHERE EXISTS(SELECT 1 FROM response_keys WHERE request_key=?1)",params![key,id])?;
            let saved:String=db.query_row("SELECT admission_id FROM response_admissions WHERE request_key=?",[key],|r|r.get(0))?;
            if saved!=id{return Err(Error::InvalidQuery)}
            Ok(())
        })
    }
    pub fn forget_unadmitted_request(&self, key: &str) -> Result<()> {
        self.write(|db|{
            db.execute("DELETE FROM response_keys WHERE request_key=?1 AND settled_at IS NULL AND NOT EXISTS(SELECT 1 FROM response_admissions WHERE request_key=?1)",[key])?;
            Ok(())
        })
    }
    pub fn delete(&self, id: &str) -> Result<bool> {
        self.write(|db|{
            db.execute("DELETE FROM conversations WHERE response_id=?",[id])?;
            let n=db.execute("DELETE FROM responses WHERE response_id=?",[id])?;
            let mut s=db.prepare("SELECT request_key FROM response_keys WHERE settled_at IS NOT NULL AND response_id=?")?;
            let keys=s.query_map([id],|r|r.get::<_,String>(0))?.collect::<Result<Vec<_>>>()?;
            for key in &keys{forget(db,key)?}
            Ok(n>0||!keys.is_empty())
        })
    }
    pub fn get_conversation(&self, name: &str) -> Result<Option<String>> {
        self.read(|db| {
            db.query_row(
                "SELECT response_id FROM conversations WHERE name=?",
                [name],
                |r| r.get(0),
            )
            .optional()
        })
    }
    pub fn set_conversation(&self, name: &str, id: &str) -> Result<()> {
        self.write(|db| {
            db.execute(
                "INSERT OR REPLACE INTO conversations(name,response_id) VALUES (?,?)",
                params![name, id],
            )?;
            Ok(())
        })
    }
    pub fn len(&self) -> Result<usize> {
        self.read(|db| db.query_row("SELECT count(*) FROM responses", [], |r| r.get(0)))
    }
    pub fn is_empty(&self) -> Result<bool> {
        self.len().map(|n| n == 0)
    }
}

crate::native::inputs::required! {
    Item {
        id,
    }
}
