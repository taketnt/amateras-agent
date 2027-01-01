//! Each mailbox is bound to a profile. Writers use a revision fence, including refresh and cancellation.
use super::session_bot::{delivery_id, record_shape, RecordKind};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
pub type BotResult<T> = Result<T, &'static str>;
pub const STORAGE: &str = "storage_unavailable";
pub const CONFLICT: &str = "admission_conflict";
#[derive(Clone)]
pub struct Receipt {
    pub revision: i64,
    pub value: Value,
    pub updated: f64,
}
pub struct Mailbox<'a> {
    db: &'a Connection,
    home: String,
}
impl<'a> Mailbox<'a> {
    pub fn new(db: &'a Connection, home: &str) -> BotResult<Self> {
        if home.is_empty() {
            return Err("profile_mismatch");
        }
        db.execute_batch("CREATE TABLE IF NOT EXISTS bot_delivery_receipts(
            home TEXT NOT NULL,delivery_id TEXT NOT NULL,revision INTEGER NOT NULL,
            record TEXT NOT NULL,updated REAL NOT NULL,PRIMARY KEY(home,delivery_id));
            CREATE TABLE IF NOT EXISTS bot_delivery_versions(home TEXT PRIMARY KEY, generation INTEGER NOT NULL);").map_err(|_|STORAGE)?;
        Ok(Self {
            db,
            home: home.into(),
        })
    }
    pub fn home(&self) -> &str {
        &self.home
    }
    pub fn read_receipt(&self, key: &str) -> BotResult<Option<Receipt>> {
        delivery_id(key)?;
        let row:Option<(i64,String,f64)>=self.db.query_row("SELECT revision,record,updated FROM bot_delivery_receipts WHERE home=?1 AND delivery_id=?2",
            params![self.home,key],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).optional().map_err(|_|STORAGE)?;
        let Some((revision, body, updated)) = row else {
            return Ok(None);
        };
        let value: Value = serde_json::from_str(&body).map_err(|_| "malformed_receipt")?;
        record_shape(key, &value)?;
        if !value["profile_home"].is_null() && value["profile_home"] != self.home.as_str() {
            return Err("profile_mismatch");
        }
        Ok(Some(Receipt {
            revision,
            value,
            updated,
        }))
    }
    pub fn scan_receipts(&self) -> BotResult<(Vec<Receipt>, usize)> {
        let mut stmt=self.db.prepare("SELECT delivery_id FROM bot_delivery_receipts WHERE home=?1 ORDER BY updated,delivery_id").map_err(|_|STORAGE)?;
        let rows = stmt
            .query_map([&self.home], |r| r.get::<_, String>(0))
            .map_err(|_| STORAGE)?;
        let mut records = vec![];
        let mut skipped = 0;
        for key in rows {
            match self.read_receipt(&key.map_err(|_| STORAGE)?) {
                Ok(Some(row)) => records.push(row),
                Ok(None) => {}
                Err(STORAGE) => return Err(STORAGE),
                Err(_) => skipped += 1,
            }
        }
        Ok((records, skipped))
    }
    fn replace(&self, key: &str, value: &Value, revision: i64, now: f64) -> BotResult<Receipt> {
        if !now.is_finite() {
            return Err("invalid_params");
        }
        record_shape(key, value)?;
        if !value["profile_home"].is_null() && value["profile_home"] != self.home.as_str() {
            return Err("profile_mismatch");
        }
        let next: i64 = self
            .db
            .query_row(
                "INSERT INTO bot_delivery_versions(home,generation) VALUES(?1,1)
            ON CONFLICT(home) DO UPDATE SET generation=generation+1 RETURNING generation",
                [&self.home],
                |r| r.get(0),
            )
            .map_err(|_| STORAGE)?;
        let n=if revision==0{
            self.db.execute("INSERT INTO bot_delivery_receipts(home,delivery_id,revision,record,updated) VALUES(?1,?2,?5,?3,?4) ON CONFLICT(home,delivery_id) DO NOTHING",
                params![self.home,key,value.to_string(),now,next])
        }else{
            self.db.execute("UPDATE bot_delivery_receipts SET revision=?1,record=?2,updated=?3 WHERE home=?4 AND delivery_id=?5 AND revision=?6",
                params![next,value.to_string(),now,self.home,key,revision])
        }.map_err(|_|STORAGE)?;
        if n != 1 {
            return Err(CONFLICT);
        }
        Ok(Receipt {
            revision: next,
            value: value.clone(),
            updated: now,
        })
    }
    pub fn write_receipt(&self, record: &Value, expected: i64, now: f64) -> BotResult<Receipt> {
        let key = delivery_id(record["delivery_id"].as_str().ok_or("invalid_params")?)?;
        let current = self.read_receipt(key)?;
        if current.as_ref().map_or(0, |r| r.revision) != expected {
            return Err(CONFLICT);
        }
        let Some(old) = current else {
            return self.replace(key, record, 0, now);
        };
        let mut merged = old.value.clone();
        if old.value["principal_id"].is_string() {
            for k in [
                "profile_home",
                "session_id",
                "principal_id",
                "message",
                "author",
                "notification_category",
                "presentation",
                "operator",
            ] {
                if old.value[k] != record[k] {
                    return Err(CONFLICT);
                }
            }
            if old.value["admission_id"].is_string()
                && old.value["admission_id"] != record["admission_id"]
            {
                return Err(CONFLICT);
            }
            if old.value["retry"]["refused"] == "cancelled"
                && record["retry"]["refused"] != "cancelled"
            {
                return Err(CONFLICT);
            }
        }
        merged
            .as_object_mut()
            .ok_or(CONFLICT)?
            .extend(record.as_object().ok_or(CONFLICT)?.clone());
        if merged == old.value {
            return Ok(old);
        }
        if matches!(
            old.value["status"].as_str(),
            Some("settled" | "failed" | "cancelled")
        ) {
            return Err(CONFLICT);
        }
        self.replace(key, &merged, expected, now)
    }
    fn pin(&self, key: &str, revision: i64) -> BotResult<Receipt> {
        let row = self.read_receipt(key)?.ok_or("not_found")?;
        if row.revision != revision || record_shape(key, &row.value)? != RecordKind::Pin {
            return Err(CONFLICT);
        }
        Ok(row)
    }
    pub fn withdraw_pin(&self, key: &str, revision: i64) -> BotResult<bool> {
        self.pin(key, revision)?;
        self.db.execute("DELETE FROM bot_delivery_receipts WHERE home=?1 AND delivery_id=?2 AND revision=?3",params![self.home,key,revision]).map(|n|n==1).map_err(|_|STORAGE)
    }
    pub fn requeue_pin(&self, key: &str, revision: i64, now: f64) -> BotResult<Receipt> {
        let mut v = self.pin(key, revision)?.value;
        if !v["owner"].is_object() {
            return Err(CONFLICT);
        }
        if let Some(obj) = v.as_object_mut() {
            for k in ["profile_home", "session_id", "principal_id", "operator"] {
                obj.remove(k);
            }
        }
        v["status"] = json!("queued");
        self.replace(key, &v, revision, now)
    }
    pub fn refuse_pin(&self, key: &str, revision: i64, now: f64) -> BotResult<Receipt> {
        let mut v = self.pin(key, revision)?.value;
        v["refused"] = json!(true);
        v["status"] = json!("failed");
        v["reply"] = json!("");
        v["error"] = json!("Bot Chat delivery was refused");
        v["reason"] = json!("agent_blocked");
        self.replace(key, &v, revision, now)
    }
}
#[derive(Default)]
pub struct RefreshIndex {
    sessions: BTreeMap<String, String>,
    pending: BTreeSet<String>,
    dirty: BTreeSet<String>,
}
impl RefreshIndex {
    pub fn remember_receipt(&mut self, record: &Value) {
        let Some(key) = record["delivery_id"].as_str() else {
            return;
        };
        if matches!(
            record["status"].as_str(),
            Some("settled" | "failed" | "cancelled")
        ) {
            self.sessions.remove(key);
            self.dirty.remove(key);
        } else if let Some(s) = record["session_id"].as_str() {
            self.sessions.insert(key.into(), s.into());
        }
    }
    pub fn wake_bot_receipts(&mut self, session: &str, stopping: bool) -> Vec<String> {
        let mut start = vec![];
        if !stopping {
            for (key, s) in &self.sessions {
                if s != session {
                    continue;
                }
                if self.pending.insert(key.clone()) {
                    start.push(key.clone());
                } else {
                    self.dirty.insert(key.clone());
                }
            }
        }
        start
    }
    pub fn finish_refresh(&mut self, key: &str) -> bool {
        if self.dirty.remove(key) && self.sessions.contains_key(key) {
            return true;
        }
        self.pending.remove(key);
        false
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Record {
        admission_id,
        notification_category => "result",
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Current {
        admission_id,
        notification_category => "result",
        principal_id,
        status,
    }
}

crate::native::inputs::required! {
    Current {
        admission_id,
    }
    Record {
        delivery_id,
        session_id,
        status,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Current {
        owner ["owner"],
    }
}

crate::native::inputs::assign! {
    Ticket {
        set_status ["status"] => "queued",
    }
}

crate::native::inputs::checks! {
    Current {
        status_is_ambiguous ["status"] eq => "ambiguous",
        status_is_not_ambiguous ["status"] ne => "ambiguous",
    }
}
