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
