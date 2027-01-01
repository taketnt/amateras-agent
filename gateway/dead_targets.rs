//! Durable unreachable-chat registry on the active profile's database.
use rusqlite::{params, Connection, Result, TransactionBehavior};
use serde_json::Value;

pub fn classify_dead_error(error: &str) -> Option<&'static str> {
    let s = error.to_ascii_lowercase();
    let any = |xs: &[&str]| xs.iter().any(|x| s.contains(*x));
    if any(&[
        "message_too_long",
        "too long",
        "can't parse entities",
        "cant parse entities",
        "can't find end",
        "unsupported start tag",
    ]) || (s.contains("entity") && s.contains("parse"))
        || (s.contains("bad request") && s.contains("entit"))
    {
        return None;
    }
    if any(&[
        "forbidden",
        "bot was blocked",
        "blocked by the user",
        "user is deactivated",
        "not enough rights",
        "have no rights",
        "not a member",
    ]) {
        return Some("forbidden");
    }
    (s.contains("chat not found")
        && !any(&[
            "message to edit not found",
            "message to reply not found",
            "thread not found",
            "topic_deleted",
            "message_id_invalid",
        ]))
    .then_some("not_found")
}

pub fn refused_for_good(result: &Value) -> bool {
    result["raw_response"]["permanent"] == true
}

pub struct DeadTargetRegistry<'a> {
    db: &'a mut Connection,
    profile: &'a str,
}
impl<'a> DeadTargetRegistry<'a> {
    pub fn new(db: &'a mut Connection, profile: &'a str) -> Result<Self> {
        db.execute_batch("CREATE TABLE IF NOT EXISTS gateway_dead_targets(profile TEXT NOT NULL,platform TEXT NOT NULL,chat TEXT NOT NULL,reason TEXT NOT NULL,marked_at REAL NOT NULL,PRIMARY KEY(profile,platform,chat));")?;
        Ok(Self { db, profile })
    }
    pub fn is_dead(&self, platform: &str, chat: &str) -> Result<bool> {
        self.db.query_row("SELECT EXISTS(SELECT 1 FROM gateway_dead_targets WHERE profile=? AND platform=? AND chat=?)",params![self.profile,platform.trim().to_ascii_lowercase(),chat.trim()],|r|r.get(0))
    }
    pub fn mark_dead(
        &mut self,
        platform: &str,
        chat: &str,
        reason: &str,
        now: f64,
    ) -> Result<bool> {
        if chat.trim().is_empty() {
            return Ok(false);
        }
        let p = platform.trim().to_ascii_lowercase();
        let reason: String = reason.chars().take(200).collect();
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let added=tx.execute("INSERT OR IGNORE INTO gateway_dead_targets(profile,platform,chat,reason,marked_at) VALUES(?,?,?,?,?)",params![self.profile,p,chat.trim(),reason,now])?==1;
        if !added {
            tx.execute("UPDATE gateway_dead_targets SET reason=?, marked_at=? WHERE profile=? AND platform=? AND chat=?",params![reason,now,self.profile,p,chat.trim()])?;
        }
        tx.commit()?;
        Ok(added)
    }
    pub fn clear(&self, platform: &str, chat: &str) -> Result<bool> {
        Ok(self.db.execute(
            "DELETE FROM gateway_dead_targets WHERE profile=? AND platform=? AND chat=?",
            params![
                self.profile,
                platform.trim().to_ascii_lowercase(),
                chat.trim()
            ],
        )? == 1)
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Raw {
        permanent,
    }
}
