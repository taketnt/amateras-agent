//! Durable reservations for a single local Gateway per Amateras home.
use rusqlite::{params, Connection, OpenFlags, OptionalExtension};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{fs::OpenOptions, sync::Mutex, time::Duration};

pub(super) const RETENTION_SECONDS: u64 = 24 * 60 * 60;

// A legacy row may be unreadable or lack a clock. Keep its reservation
// rather than risk executing an uncertain request twice. The index and
// deletion use exactly the same expression for old and new databases.
const SETTLED_AT: &str = "CASE WHEN json_valid(status_json) THEN
    CASE WHEN json_type(status_json,'$.updated_at') IN ('integer','real')
         AND json_extract(status_json,'$.status') IN ('completed','failed','cancelled','interrupted')
         AND json_extract(status_json,'$.run_id') = run_id
    THEN json_extract(status_json,'$.updated_at') END END";

fn prune_terminal(db: &Connection, scope: &str, now: f64) -> rusqlite::Result<()> {
    let cutoff = now - RETENTION_SECONDS as f64;
    db.execute(&format!("DELETE FROM run_idempotency WHERE active=0 AND scope=?1 AND ({SETTLED_AT})>0 AND ({SETTLED_AT})<?2"),params![scope,cutoff])?;
    Ok(())
}
pub(super) fn expired(state: &Value, now: f64) -> bool {
    matches!(
        state["status"].as_str(),
        Some("completed" | "failed" | "cancelled" | "interrupted")
    ) && state["updated_at"]
        .as_f64()
        .is_some_and(|t| t > 0.0 && t < now - RETENTION_SECONDS as f64)
}

pub(super) struct StoredTurn {
    pub envelope: Value,
    pub history: Vec<Value>,
    pub conversation: Option<String>,
}

pub(super) struct Store {
    pub(super) metrics: Mutex<super::api_server::ApiMetrics>,
    pub(super) scope: String,
    pub(super) db: Mutex<Connection>,
}
fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn decode(raw: &str) -> rusqlite::Result<Value> {
    serde_json::from_str(raw).map_err(|_| rusqlite::Error::InvalidQuery)
}
impl Store {
    pub(super) fn receipt_count(&self) -> Option<u64> {
        self.db
            .lock()
            .unwrap()
            .query_row(
                "SELECT count(*) FROM run_idempotency WHERE scope=?1",
                [&self.scope],
                |r| r.get(0),
            )
            .ok()
    }
    pub fn open(token: &str) -> Result<Self, String> {
        let mut db = Self::local_db("runs_idempotency.db")?;
        db.busy_timeout(Duration::from_millis(250))
            .map_err(|e| e.to_string())?;
        // Keep the exclusive lock until shutdown. Never settle another live worker's run.
        db.execute_batch(
            "PRAGMA trusted_schema=OFF; PRAGMA synchronous=FULL; PRAGMA locking_mode=EXCLUSIVE;",
        )
        .map_err(|e| e.to_string())?;
        Self::recover(&mut db).map_err(|e| format!("cannot open Gateway run store: {e}"))?;
        Ok(Self {
            metrics: Default::default(),
            scope: digest(format!("default\0{token}").as_bytes()),
            db: Mutex::new(db),
        })
    }
    fn local_db(filename: &str) -> Result<Connection, String> {
        let path = crate::amateras_constants::state_db(true)?.with_file_name(filename);
        let mut opts = OpenOptions::new();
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
        let db = Connection::open_with_flags(
            crate::amateras_constants::resolve_parent(&path)?,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )
        .map_err(|e| e.to_string())?;
        db.execute_batch("PRAGMA trusted_schema=OFF;")
            .map_err(|e| e.to_string())?;
        Ok(db)
    }
    pub(super) fn attach_approvals(
        &self,
        gate: crate::approval::gate::Gate,
    ) -> Result<crate::approval::gate::Gate, String> {
        gate.with_storage(
            Self::local_db("tool_approvals.db")?,
            "local",
            &self.scope,
            "gateway",
        )
        .map_err(String::from)
    }
    fn recover(db: &mut Connection) -> rusqlite::Result<()> {
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Exclusive)?;
        let app: i64 = tx.query_row("PRAGMA application_id", [], |r| r.get(0))?;
        let version: i64 = tx.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if app == 0
            && version == 0
            && tx.query_row("SELECT count(*) FROM sqlite_master", [], |r| {
                r.get::<_, i64>(0)
            })? == 0
        {
            tx.execute_batch(
                "PRAGMA application_id=0x414D5255; PRAGMA user_version=1;
                CREATE TABLE run_idempotency(
                    run_id TEXT PRIMARY KEY,scope TEXT NOT NULL,idempotency_key TEXT,
                    fingerprint TEXT NOT NULL,status_json TEXT NOT NULL,active INTEGER NOT NULL,
                    UNIQUE(scope,idempotency_key));",
            )?;
        } else if app != 0x414D5255 || version != 1 {
            return Err(rusqlite::Error::InvalidQuery);
        }
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS stored_responses(
            scope TEXT NOT NULL, id TEXT NOT NULL, envelope TEXT NOT NULL,
            transcript TEXT NOT NULL, PRIMARY KEY(scope,id));
            CREATE TABLE IF NOT EXISTS conversation_heads(
                scope TEXT NOT NULL, name_hash TEXT NOT NULL, response_id TEXT NOT NULL,
                PRIMARY KEY(scope,name_hash), UNIQUE(scope,response_id));
            CREATE TRIGGER IF NOT EXISTS remove_conversation_head AFTER DELETE ON stored_responses
            BEGIN
                DELETE FROM conversation_heads WHERE scope=OLD.scope AND response_id=OLD.id;
            END;",
        )?;
        super::api_server_store::session_schema(&tx)?;
        tx.execute_batch(&format!("CREATE INDEX IF NOT EXISTS terminal_by_time ON run_idempotency(scope,({SETTLED_AT})) WHERE active=0;"))?;
        {
            let mut q =
                tx.prepare("SELECT run_id,status_json FROM run_idempotency WHERE active=1")?;
            let rows = q
                .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            for (id, raw) in rows {
                let mut status = decode(&raw)?;
                if status["run_id"] != id {
                    return Err(rusqlite::Error::InvalidQuery);
                }
                status["status"] = "interrupted".into();
                status["interrupted"] = true.into();
                status["completed"] = false.into();
                if status["delivery"] == "steered" {
                    status["steer_evidence"] = "unknown".into();
                }
                Self::close_unfinished(&tx, &status)?;
                status["last_event"] = "run.interrupted".into();
                status["error"] = "The gateway restarted before this run settled.".into();
                status["updated_at"] = super::api_server_runs::now().into();
                tx.execute(
                    "UPDATE run_idempotency SET active=0,status_json=?1 WHERE run_id=?2",
                    params![status.to_string(), id],
                )?;
            }
        }
        tx.commit()
    }
    pub fn lookup(&self, key: &str) -> rusqlite::Result<Option<(String, Value)>> {
        let db = self.db.lock().unwrap();
        prune_terminal(&db, &self.scope, super::api_server_runs::now())?;
        let row=db.query_row("SELECT fingerprint,status_json FROM run_idempotency WHERE scope=?1 AND idempotency_key=?2",
            params![self.scope,key],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?))).optional()?;
        row.map(|(fp, s)| Ok((fp, decode(&s)?))).transpose()
    }
    pub fn status_for_run(&self, id: &str) -> rusqlite::Result<Option<Value>> {
        let db = self.db.lock().unwrap();
        let raw = db
            .query_row(
                "SELECT status_json FROM run_idempotency WHERE scope=?1 AND run_id=?2",
                params![self.scope, id],
                |r| r.get::<_, String>(0),
            )
            .optional()?;
        let state = raw.as_deref().map(decode).transpose()?;
        Ok(state.filter(|state| !expired(state, super::api_server_runs::now())))
    }
    pub fn new_id(&self) -> rusqlite::Result<String> {
        self.db
            .lock()
            .unwrap()
            .query_row("SELECT 'run_' || lower(hex(randomblob(16)))", [], |r| {
                r.get(0)
            })
    }
    // A null transcript means this response cannot be a conversation
    // parent. Reserve it in the same transaction as the run, before
    // response.created can make the identifier visible to the client.
    pub fn reserve(
        &self,
        key: Option<&str>,
        fp: &str,
        state: &Value,
        initial: Option<&Value>,
        model_settings: Option<&Value>,
    ) -> rusqlite::Result<()> {
        let mut conn = self.db.lock().unwrap();
        let db = conn.transaction()?;
        if key.is_none() {
            prune_terminal(&db, &self.scope, super::api_server_runs::now())?;
        }
        db.execute(
            "INSERT INTO run_idempotency VALUES(?1,?2,?3,?4,?5,1)",
            params![
                state["run_id"].as_str(),
                self.scope,
                key,
                fp,
                state.to_string()
            ],
        )?;
        if let Some(settings) = model_settings {
            let id = state["session_id"]
                .as_str()
                .ok_or(rusqlite::Error::InvalidQuery)?;
            super::api_server_store::persist_model(&db, &self.scope, id, settings)
                .map_err(|_| rusqlite::Error::InvalidQuery)?;
        }
        if let Some(env) = initial {
            db.execute("INSERT INTO stored_responses(scope,id,envelope,transcript) VALUES(?1,?2,?3,'null')",
                params![self.scope,env["id"].as_str(),env.to_string()])?;
            if let Some(id) = state["session_id"].as_str() {
                db.execute(
                    "INSERT INTO api_session_responses(scope,session_id,response_id) VALUES(?,?,?)",
                    params![self.scope, id, env["id"].as_str()],
                )?;
            }
            Self::prune(&db, &self.scope)?;
        }
        db.commit()
    }

    fn prune(db: &Connection, scope: &str) -> rusqlite::Result<()> {
        db.execute(
            "DELETE FROM stored_responses WHERE scope=?1 AND rowid NOT IN (
                SELECT rowid FROM stored_responses WHERE scope=?1 ORDER BY rowid DESC LIMIT ?2)",
            params![
                scope,
                super::api_server_response_store::MAX_STORED_RESPONSES as i64
            ],
        )?;
        Ok(())
    }

    // Restart recovery runs before an API token is selected. Correlate by
    // the original run's scope, never by the caller's current token.
    fn close_unfinished(db: &Connection, state: &Value) -> rusqlite::Result<()> {
        let run = state["run_id"]
            .as_str()
            .ok_or(rusqlite::Error::InvalidQuery)?;
        let env = super::api_server_openai_routes::failed_response(state);
        db.execute(
            "UPDATE stored_responses SET envelope=?1 WHERE id=?2 AND transcript='null'
            AND scope=(SELECT scope FROM run_idempotency WHERE run_id=?3)",
            params![env.to_string(), format!("resp_{run}"), run],
        )?;
        Ok(())
    }
    pub fn response(&self, id: &str, history: bool) -> rusqlite::Result<Option<Value>> {
        let db = self.db.lock().unwrap();
        db.query_row(
            "SELECT CASE WHEN ?3 THEN transcript ELSE envelope END FROM stored_responses WHERE scope=?1 AND id=?2 AND (NOT ?3 OR transcript<>'null')",
            params![self.scope,id,history], |row| decode(&row.get::<_,String>(0)?)
        ).optional()
    }
    pub fn conversation_history(&self, name: &str) -> rusqlite::Result<Option<Value>> {
        self.db
            .lock()
            .unwrap()
            .query_row(
                "SELECT r.transcript FROM conversation_heads h JOIN stored_responses r
             ON r.scope=h.scope AND r.id=h.response_id WHERE h.scope=?1 AND h.name_hash=?2",
                params![self.scope, digest(name.as_bytes())],
                |row| decode(&row.get::<_, String>(0)?),
            )
            .optional()
    }
    pub fn delete_response(&self, id: &str) -> rusqlite::Result<bool> {
        Ok(self.db.lock().unwrap().execute(
            "DELETE FROM stored_responses WHERE scope=?1 AND id=?2",
            params![self.scope, id],
        )? == 1)
    }
    pub fn update_status(&self, state: &Value, saved: Option<StoredTurn>) -> rusqlite::Result<()> {
        self.finish_group(state, saved, &[], &Value::Null, None)
    }
    /// A single commit settles the head and every attached request.
    pub(super) fn finish_group(
        &self,
        state: &Value,
        saved: Option<StoredTurn>,
        attached: &[Value],
        input: &Value,
        author: Option<&Value>,
    ) -> rusqlite::Result<()> {
        let mut conn = self.db.lock().unwrap();
        let db = conn.transaction()?;
        for state in std::iter::once(state).chain(attached) {
            let changed=db.execute("UPDATE run_idempotency SET status_json=?1,active=0 WHERE scope=?2 AND run_id=?3 AND active=1",
            params![state.to_string(),self.scope,state["run_id"].as_str()])?;
            if changed != 1 {
                return Err(rusqlite::Error::QueryReturnedNoRows);
            }
        }
        super::api_server_store::commit_chat(&db, &self.scope, state, input, author)?;
        if let Some(StoredTurn {
            envelope: env,
            history,
            conversation,
        }) = saved
        {
            // DELETE may have removed the reservation while the turn ran.
            // A completed turn must never recreate it or advance its head.
            let retained=db.execute(
                "UPDATE stored_responses SET envelope=?3,transcript=?4 WHERE scope=?1 AND id=?2 AND transcript='null'",
                params![
                    self.scope,
                    env["id"].as_str(),
                    env.to_string(),
                    Value::Array(history).to_string()
                ],
            )?;
            if retained == 0 {
                return db.commit();
            }
            if let Some(name) = conversation {
                db.execute(
                    "INSERT INTO conversation_heads(scope,name_hash,response_id) VALUES (?1,?2,?3)
                    ON CONFLICT(scope,name_hash) DO UPDATE SET response_id=excluded.response_id",
                    params![self.scope, digest(name.as_bytes()), env["id"].as_str()],
                )?;
            }
        } else {
            Self::close_unfinished(&db, state)?;
        }
        db.commit()
    }
}
