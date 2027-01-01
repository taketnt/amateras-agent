//! Per-profile sent-message index. Readers must verify local media paths.
use rusqlite::{params, Connection, OptionalExtension, Result, TransactionBehavior};
use serde_json::{json, Value};
use std::collections::BTreeSet;

pub struct RichSentStore<'a> {
    db: &'a mut Connection,
    profile: &'a str,
}
impl<'a> RichSentStore<'a> {
    pub fn new(db: &'a mut Connection, profile: &'a str) -> Result<Self> {
        db.execute_batch("CREATE TABLE IF NOT EXISTS gateway_rich_sent(profile TEXT NOT NULL,chat TEXT NOT NULL,msg TEXT NOT NULL,ts INTEGER NOT NULL,body TEXT NOT NULL,PRIMARY KEY(profile,chat,msg));")?;
        Ok(Self { db, profile })
    }
    fn entry(&self, chat: &str, msg: &str) -> Result<Value> {
        let raw: Option<String> = self
            .db
            .query_row(
                "SELECT body FROM gateway_rich_sent WHERE profile=? AND chat=? AND msg=?",
                params![self.profile, chat, msg],
                |r| r.get(0),
            )
            .optional()?;
        Ok(raw
            .and_then(|s| serde_json::from_str::<Value>(&s).ok())
            .filter(Value::is_object)
            .unwrap_or_else(|| json!({})))
    }
    fn update(&mut self, chat: &str, msg: &str, key: &str, value: Value, now: i64) -> Result<()> {
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute("INSERT INTO gateway_rich_sent(profile,chat,msg,ts,body) VALUES(?,?,?,?,?)
            ON CONFLICT(profile,chat,msg) DO UPDATE SET ts=excluded.ts,body=json_patch(body,excluded.body)",
            params![self.profile,chat,msg,now,json!({(key):value,"ts":now}).to_string()])?;
        tx.execute("DELETE FROM gateway_rich_sent WHERE rowid IN (SELECT rowid FROM gateway_rich_sent WHERE profile=? ORDER BY ts DESC,rowid DESC LIMIT -1 OFFSET 1000)",[self.profile])?;
        tx.commit()
    }
    pub fn record(&mut self, chat: &str, msg: &str, text: &str, now: i64) -> Result<()> {
        if text.is_empty() {
            return Ok(());
        }
        self.update(
            chat,
            msg,
            "t",
            Value::String(text.chars().take(2000).collect()),
            now,
        )
    }
    pub fn record_media(
        &mut self,
        chat: &str,
        msg: &str,
        media: &[(String, String)],
        now: i64,
    ) -> Result<()> {
        if media.is_empty() {
            return Ok(());
        }
        let pairs = media
            .iter()
            .filter(|(p, _)| !p.is_empty())
            .map(|(p, m)| json!([p, m]))
            .collect();
        self.update(chat, msg, "m", Value::Array(pairs), now)
    }
    pub fn record_marker(
        &mut self,
        chat: &str,
        ids: &[String],
        key: &str,
        value: &str,
        now: i64,
    ) -> Result<()> {
        if matches!(key, "t" | "m" | "ts" | "") {
            return Err(rusqlite::Error::InvalidQuery);
        }
        let mut seen = BTreeSet::new();
        for id in ids {
            if seen.insert(id) {
                self.update(chat, id, key, json!(value), now)?;
            }
        }
        Ok(())
    }
    pub fn lookup(&self, chat: &str, msg: &str) -> Result<Option<String>> {
        self.lookup_marker(chat, msg, "t")
    }
    pub fn lookup_marker(&self, chat: &str, msg: &str, key: &str) -> Result<Option<String>> {
        Ok(self.entry(chat, msg)?[key]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_owned))
    }
    pub fn lookup_media(
        &self,
        chat: &str,
        msg: &str,
        allowed_file: impl Fn(&str) -> bool,
    ) -> Result<Vec<(String, String)>> {
        Ok(self.entry(chat, msg)?["m"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|row| {
                let path = row.get(0)?.as_str()?;
                allowed_file(path)
                    .then(|| (path.to_owned(), row[1].as_str().unwrap_or("").to_owned()))
            })
            .collect())
    }
}

pub const MAX_ENTRIES: usize = 1000;
pub const MAX_TEXT_CHARS: usize = 2000;
