use rusqlite::{OptionalExtension, Transaction};

pub(crate) fn get(tx: &Transaction<'_>, key: &str) -> rusqlite::Result<Option<String>> {
    tx.query_row("SELECT value FROM state_meta WHERE key=?1", [key], |row| {
        row.get(0)
    })
    .optional()
}

pub(crate) fn set(tx: &Transaction<'_>, key: &str, value: &str) -> rusqlite::Result<()> {
    tx.execute(
        "INSERT OR REPLACE INTO state_meta(key,value) VALUES(?1,?2)",
        [key, value],
    )?;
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
