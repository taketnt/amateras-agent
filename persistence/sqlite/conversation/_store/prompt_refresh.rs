use rusqlite::{params, Connection, Result, TransactionBehavior};

pub const PROFILE_KEY: &str = "prompt_refresh.epoch";
pub const SESSION_KEY_PREFIX: &str = "prompt_refresh.epoch:";

pub fn request_prompt_refresh(db: &mut Connection, sid: Option<&str>) -> Result<i64> {
    let key = sid.map_or_else(
        || PROFILE_KEY.to_owned(),
        |s| format!("{SESSION_KEY_PREFIX}{s}"),
    );
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let current: i64 = tx.query_row(
        "SELECT COALESCE(MAX(CAST(value AS INTEGER)),0) FROM state_meta
        WHERE key=?1 OR substr(key,1,length(?2))=?2",
        [PROFILE_KEY, SESSION_KEY_PREFIX],
        |r| r.get(0),
    )?;
    let epoch = current
        .checked_add(1)
        .ok_or(rusqlite::Error::InvalidQuery)?;
    tx.execute(
        "INSERT INTO state_meta(key,value) VALUES(?1,?2)
        ON CONFLICT(key) DO UPDATE SET value=excluded.value",
        params![key, epoch.to_string()],
    )?;
    tx.commit()?;
    Ok(epoch)
}
pub fn prompt_refresh_epoch(db: &Connection, sid: &str) -> Result<i64> {
    db.query_row(
        "SELECT COALESCE(MAX(CAST(value AS INTEGER)),0) FROM state_meta WHERE key IN (?1,?2)",
        params![PROFILE_KEY, format!("{SESSION_KEY_PREFIX}{sid}")],
        |r| r.get(0),
    )
}
pub fn count_sessions_with_stored_prompt(db: &Connection) -> Result<i64> {
    db.query_row("SELECT COUNT(*) FROM sessions WHERE system_prompt_hash IS NOT NULL OR system_prompt IS NOT NULL",[],|r|r.get(0))
}
