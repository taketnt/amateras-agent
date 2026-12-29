use super::{
    core::session_row_dict,
    local::POLICY_PREFIX,
    sql_common::{id_chunks, placeholders, sql_session_last_active},
};
use crate::persistence::sqlite::_state::keys::{
    cron_run_from_request, legacy_cron_run_job, CRON_PRINCIPAL_ID,
};
use rusqlite::{params, params_from_iter, Connection, OptionalExtension, Result};
use serde_json::{json, Value};
use std::collections::HashMap;

fn preview(db: &Connection, id: &str, after: Option<i64>, since: Option<f64>) -> Result<String> {
    let mut q=db.prepare("SELECT body FROM messages WHERE session_id=?1 AND (?2 IS NULL OR rowid>?2)
        AND (?3 IS NULL OR json_extract(body,'$.timestamp')>=?3) AND json_extract(body,'$.role')='user' ORDER BY seq")?;
    let mut rows = q.query(params![id, after, since])?;
    while let Some(row) = rows.next()? {
        let Ok(msg) = serde_json::from_str::<Value>(&row.get::<_, String>(0)?) else {
            continue;
        };
        if msg["display_kind"] == "hidden" || msg["_compressed_summary"] == true {
            continue;
        }
        let Some(s) = msg["content"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        if s.starts_with("[CONTEXT SUMMARY]:") || s.starts_with("[CONTEXT COMPACTION") {
            continue;
        }
        return Ok(s
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .chars()
            .take(120)
            .collect());
    }
    Ok(String::new())
}
pub fn hydrate_branch_first_messages(db: &Connection, rows: &mut [Value]) -> Result<()> {
    for row in rows {
        if row["_branched_from"].as_str().is_none_or(str::is_empty) {
            continue;
        }
        let id = row["_lineage_root_id"]
            .as_str()
            .or_else(|| row["id"].as_str())
            .unwrap_or_default();
        let fork = row["fork_after_row_id"].as_i64();
        let since = fork
            .is_none()
            .then(|| row["started_at"].as_f64().unwrap_or(0.) - 0.001);
        let s = preview(db, id, fork, since)?;
        if !s.is_empty() {
            row["first_branch_message"] = json!(s);
        }
    }
    Ok(())
}
pub fn distinct_session_cwds(db: &Connection, include_archived: bool) -> Result<Vec<Value>> {
    let mut q = db.prepare(
        "SELECT cwd,COUNT(*) sessions,MAX(COALESCE(ended_at,started_at,0)) last_active
        FROM sessions WHERE TRIM(cwd)!='' AND (?1 OR archived=0) GROUP BY cwd",
    )?;
    let rows = q.query_map([include_archived], session_row_dict)?;
    rows.collect()
}
pub fn session_last_active(db: &Connection, id: &str) -> Result<Option<f64>> {
    Ok(db
        .query_row(
            &format!(
                "SELECT {} FROM sessions s WHERE s.id=?",
                sql_session_last_active("s")
            ),
            [id],
            |r| r.get::<_, Option<f64>>(0),
        )
        .optional()?
        .flatten())
}
pub fn get_session_rich_rows_batch(
    db: &Connection,
    ids: &[String],
    compact: bool,
    include_preview: bool,
) -> Result<HashMap<String, Value>> {
    let mut out = HashMap::new();
    for chunk in id_chunks(ids) {
        let mut q=db.prepare(&format!("SELECT s.*,COALESCE(sp.prompt,s.system_prompt) AS _system_prompt_resolved,{} AS last_active
            FROM sessions s LEFT JOIN system_prompts sp ON sp.hash=s.system_prompt_hash WHERE s.id IN ({})",
            sql_session_last_active("s"),placeholders(chunk.len())))?;
        let mut rows = q
            .query_map(params_from_iter(chunk), session_row_dict)?
            .collect::<Result<Vec<_>>>()?;
        if include_preview {
            hydrate_branch_first_messages(db, &mut rows)?;
        }
        for mut row in rows {
            let id = row["id"].as_str().unwrap_or_default().to_owned();
            if compact {
                if let Some(map) = row.as_object_mut() {
                    for key in [
                        "system_prompt",
                        "system_prompt_hash",
                        "git_metadata_generation",
                    ] {
                        map.remove(key);
                    }
                }
            }
            row["preview"] = if include_preview {
                Value::String(preview(db, &id, None, None)?)
            } else {
                Value::String(String::new())
            };
            out.insert(id, row);
        }
    }
    Ok(out)
}
pub fn get_session_rich_row(db: &Connection, id: &str, compact: bool) -> Result<Option<Value>> {
    Ok(get_session_rich_rows_batch(db, &[id.into()], compact, true)?.remove(id))
}
pub fn cron_run_identity(db: &Connection, id: &str) -> Result<Option<Value>> {
    if let Some(job) = legacy_cron_run_job(id) {
        return Ok(Some(json!({"cron_job_id":job,"cron_execution_id":null})));
    }
    if !db.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='session_admissions')",[],|r|r.get::<_,bool>(0))? {return Ok(None);}
    let request:Option<String>=db.query_row("SELECT request_id FROM session_admissions WHERE principal_id=? AND target_session_id=? ORDER BY seq LIMIT 1",
        params![CRON_PRINCIPAL_ID,id],|r|r.get(0)).optional()?;
    let Some(request) = request else {
        return Ok(None);
    };
    let policy: Option<String> = db
        .query_row(
            "SELECT value FROM state_meta WHERE key=?",
            [format!("{POLICY_PREFIX}{id}")],
            |r| r.get(0),
        )
        .optional()?;
    let data: Value = policy
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    let parsed: Value = data["policy"]["request_json"]
        .as_str()
        .and_then(|s| serde_json::from_str(s).ok())
        .unwrap_or_default();
    Ok(cron_run_from_request(&request, None)
        .or_else(|| cron_run_from_request(&request, parsed["cron_job"]["id"].as_str()))
        .map(|(job, run)| json!({"cron_job_id":job,"cron_execution_id":run})))
}
pub fn list_cron_job_runs(
    db: &Connection,
    job: &str,
    limit: usize,
    offset: usize,
) -> Result<Vec<Value>> {
    let mut q =
        db.prepare("SELECT id FROM sessions WHERE source='cron' ORDER BY started_at DESC,id DESC")?;
    let mut ids = q.query([])?;
    let mut count = 0;
    let mut out = Vec::new();
    while let Some(r) = ids.next()? {
        if out.len() >= limit {
            break;
        }
        let id: String = r.get(0)?;
        let Some(identity) = cron_run_identity(db, &id)? else {
            continue;
        };
        if identity["cron_job_id"] != job {
            continue;
        }
        count += 1;
        if count <= offset {
            continue;
        }
        if let Some(mut row) = get_session_rich_row(db, &id, false)? {
            row["cron_job_id"] = json!(job);
            row["cron_execution_id"] = identity["cron_execution_id"].clone();
            out.push(row);
        }
    }
    Ok(out)
}
pub fn list_skill_scaffolded_sessions(db: &Connection, limit: usize) -> Result<Vec<Value>> {
    let mut q=db.prepare("SELECT s.id,s.title,json_extract(m.body,'$.content') AS content FROM sessions s JOIN messages m ON
        m.rowid=(SELECT m2.rowid FROM messages m2 WHERE m2.session_id=s.id AND json_extract(m2.body,'$.role')='user'
        AND json_extract(m2.body,'$.content') IS NOT NULL ORDER BY m2.seq LIMIT 1)
        WHERE s.title IS NOT NULL AND (json_extract(m.body,'$.content') LIKE ?1 OR json_extract(m.body,'$.content') LIKE ?2)
        ORDER BY s.started_at DESC LIMIT ?3")?;
    let rows = q.query_map(
        params![
            "[IMPORTANT: The user has invoked the %",
            "[IMPORTANT: The \"%",
            limit
        ],
        session_row_dict,
    )?;
    rows.collect()
}
