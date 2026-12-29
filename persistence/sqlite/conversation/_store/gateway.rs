use super::core::session_row_dict;
use rusqlite::{params, Connection};
use serde_json::Value;

pub fn list_gateway_sessions(
    db: &Connection,
    platform: Option<&str>,
    active_only: bool,
) -> rusqlite::Result<Vec<Value>> {
    let mut q=db.prepare("SELECT s.*,COALESCE(sp.prompt,s.system_prompt) AS _system_prompt_resolved,
        COALESCE(s.last_active,s.updated_at,s.started_at) AS last_active
        FROM sessions s LEFT JOIN system_prompts sp ON sp.hash=s.system_prompt_hash
        WHERE s.session_key IS NOT NULL AND s.rowid=(SELECT other.rowid FROM sessions other
        WHERE other.session_key=s.session_key ORDER BY other.started_at DESC,other.rowid DESC LIMIT 1)
        AND s.archived=0 AND (?1 IS NULL OR s.source=?1 COLLATE NOCASE)
        AND (?2=0 OR s.ended_at IS NULL) ORDER BY COALESCE(s.last_active,s.updated_at,s.started_at) DESC,s.id")?;
    let rows = q.query_map(
        params![platform.filter(|s| !s.is_empty()), active_only],
        session_row_dict,
    )?;
    rows.collect()
}
