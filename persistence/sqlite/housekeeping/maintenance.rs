use rusqlite::Transaction;

pub(crate) fn list_idle_archive_candidates(
    tx: &Transaction<'_>,
    days: u32,
) -> rusqlite::Result<Vec<String>> {
    let mut q = tx.prepare(
        "SELECT id FROM sessions WHERE archived=0 AND pinned=0 AND phase='complete'
        AND updated_at < CAST(strftime('%s','now') AS INTEGER) - ?1 ORDER BY id",
    )?;
    let rows = q.query_map([i64::from(days) * 86400], |r| r.get(0))?;
    rows.collect()
}
