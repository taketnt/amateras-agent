use rusqlite::{params, Connection, OptionalExtension, Result, Transaction};

pub const PROMPT_UNREFERENCED_SQL: &str =
    "NOT EXISTS(SELECT 1 FROM sessions WHERE system_prompt_hash=p.hash)
    AND NOT EXISTS(SELECT 1 FROM sessions WHERE tool_names=p.hash)";

pub fn drop_prompts_if_unreferenced(db: &Connection, hashes: &[Option<&str>]) -> Result<()> {
    let mut stmt = db.prepare(&format!(
        "DELETE FROM system_prompts AS p WHERE p.hash=? AND {PROMPT_UNREFERENCED_SQL}"
    ))?;
    for hash in hashes.iter().flatten().filter(|s| !s.is_empty()) {
        stmt.execute([*hash])?;
    }
    Ok(())
}
pub fn point_session_at_stored_text(
    tx: &Transaction<'_>,
    sid: &str,
    column: &str,
    hash: Option<&str>,
) -> Result<()> {
    let setter = match column {
        "system_prompt_hash" => "system_prompt_hash=?1,system_prompt=NULL",
        "tool_names" => "tool_names=?1",
        _ => return Err(rusqlite::Error::InvalidColumnName(column.into())),
    };
    let old: Option<String> = tx
        .query_row(
            &format!("SELECT {column} FROM sessions WHERE id=?"),
            [sid],
            |r| r.get::<_, Option<String>>(0),
        )
        .optional()?
        .flatten();
    tx.execute(
        &format!("UPDATE sessions SET {setter} WHERE id=?2"),
        params![hash, sid],
    )?;
    drop_prompts_if_unreferenced(tx, &[hash, old.as_deref()])
}
