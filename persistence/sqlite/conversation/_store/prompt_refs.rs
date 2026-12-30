use rusqlite::{params, Connection, OptionalExtension, Result, Transaction};

pub const PROMPT_UNREFERENCED_SQL: &str =
    "NOT EXISTS(SELECT 1 FROM sessions WHERE system_prompt_hash=p.hash)
    AND NOT EXISTS(SELECT 1 FROM sessions WHERE tool_names=p.hash)";

pub fn drop_prompts_if_unreferenced(db: &Connection, hashes: &[Option<&str>]) -> Result<()> {
    let hashes: std::collections::BTreeSet<_> = hashes
        .iter()
        .flatten()
        .copied()
        .filter(|s| !s.is_empty())
        .collect();
    if hashes.is_empty() {
        return Ok(());
    }
    let mut stmt = db.prepare(&format!(
        "DELETE FROM system_prompts AS p WHERE p.hash=? AND {PROMPT_UNREFERENCED_SQL}"
    ))?;
    for hash in hashes {
        stmt.execute([hash])?;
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

#[cfg(test)]
mod sqlite_tests {
    use super::*;
    #[test]
    fn prompt_replacement_respects_both_reference_columns() -> Result<()> {
        let mut db = Connection::open_in_memory()?;
        let tx = db.transaction()?;
        tx.execute_batch(
            "CREATE TABLE sessions(id PRIMARY KEY,system_prompt,system_prompt_hash,tool_names);
CREATE TABLE system_prompts(hash PRIMARY KEY);
INSERT INTO sessions VALUES('a','inline','shared',NULL),('b',NULL,NULL,'shared');
INSERT INTO system_prompts VALUES('shared'),('new'),('untouched'),('unused');",
        )?;
        point_session_at_stored_text(&tx, "a", "system_prompt_hash", Some("new"))?;
        assert!(tx.query_row(
            "SELECT system_prompt IS NULL FROM sessions WHERE id='a'",
            [],
            |r| r.get::<_, bool>(0)
        )?);
        assert_eq!(
            tx.query_row("SELECT count(*) FROM system_prompts", [], |r| r
                .get::<_, i64>(0))?,
            4
        );
        point_session_at_stored_text(&tx, "b", "tool_names", None)?;
        point_session_at_stored_text(&tx, "missing", "tool_names", Some("unused"))?;
        let mut q = tx.prepare("SELECT hash FROM system_prompts ORDER BY hash")?;
        let left = q
            .query_map([], |r| r.get::<_, String>(0))?
            .collect::<Result<Vec<_>>>()?;
        assert_eq!(left, ["new", "untouched"]);
        Ok(())
    }

    #[test]
    fn empty_hashes_do_not_open_storage() -> Result<()> {
        let db = Connection::open_in_memory()?;
        drop_prompts_if_unreferenced(&db, &[None, Some("")])
    }
}
