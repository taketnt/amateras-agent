//! Local session command operations on a caller-owned profile database.
use super::{
    session_export::{load_save_snapshot, render_sessions_export},
    session_export_html::generate_multi_session_html_export,
    session_export_md::{redact_session_data, Privacy},
    sessions_cmd_browse::{annotate_session_statuses, Browser},
};
use crate::persistence::{
    core::identity::SessionId,
    housekeeping::maintenance::{PruneCriteria, SessionMaintenance},
    sqlite::conversation::_store::{
        portability::get_session_rich_rows_batch,
        sessions::{get_session, resolve_session_id, set_session_archived, set_session_pinned},
        sql_common::{in_one_read, sql_session_last_active, CONTINUATION_EDGE},
        titles::set_session_title,
    },
};
use rusqlite::{params, Connection};
use serde_json::{json, Value};

pub use super::sessions_adopt::cmd_adopt;
pub use super::sessions_cmd_journal_mode::cmd_set_journal_mode;
pub use super::sessions_cmd_repair_profiles::cmd_repair_profiles;
pub use super::sessions_discard::cmd_discard;

pub struct Listing<'a> {
    pub source: Option<&'a str>,
    pub all: bool,
    pub pinned: bool,
    pub limit: usize,
}

impl Default for Listing<'_> {
    fn default() -> Self {
        Self { source: None, all: false, pinned: false, limit: 20 }
    }
}

pub fn list_sessions(db: &Connection, options: &Listing<'_>) -> rusqlite::Result<(Vec<Value>, bool)> {
    if options.limit == 0 {
        return Ok((Vec::new(), false));
    }
    let source = options.source.filter(|s| !s.is_empty());
    let unfiltered = source.is_some() || options.all || options.pinned;
    let cap = i64::try_from(options.limit.saturating_add(1)).unwrap_or(i64::MAX);
    in_one_read(db, |db| {
        let mut query = db.prepare(&format!(
            "SELECT p.id FROM sessions p
            WHERE (?1 IS NULL OR p.source=?1 OR (p.source='local' AND p.created_source=?1))
            AND (?2 OR (COALESCE(p.source,'') NOT IN ('cron','webhook','push','kanban','tool','oneshot')
                AND p.row_count>0))
            AND (?3=0 OR p.pinned=1)
            AND p.hidden=0 AND p.archived=0
            AND NOT EXISTS(SELECT 1 FROM sessions c WHERE c.parent_session_id=p.id AND {CONTINUATION_EDGE})
            ORDER BY {} DESC,p.id DESC LIMIT ?4", sql_session_last_active("p")
        ))?;
        let mut ids = query.query_map(params![source,unfiltered,options.pinned,cap], |r| r.get::<_,String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let more = ids.len() > options.limit;
        ids.truncate(options.limit);
        let mut records = get_session_rich_rows_batch(db,&ids,true,true)?;
        let mut rows = Vec::new();
        for id in ids {
            let Some(raw) = records.remove(&id) else { continue };
            let mut row = json!({"id":id});
            for key in ["source","created_source","model","title","preview","last_active","started_at",
                "pinned","workspace_key","cwd","git_repo_root","profile_name"] {
                row[key] = raw[key].clone();
            }
            row["message_count"] = raw.get("message_count").unwrap_or(&raw["row_count"]).clone();
            rows.push(row);
        }
        annotate_session_statuses(db, &mut rows);
        Ok((rows,more))
    })
}

pub fn browse(db: &Connection, options: &Listing<'_>) -> rusqlite::Result<Browser> {
    Ok(Browser::new(list_sessions(db,options)?.0))
}

pub fn stats(db: Option<&Connection>) -> rusqlite::Result<Value> {
    let Some(db) = db else { return Ok(json!({"sessions":0,"messages":0})) };
    db.query_row("SELECT (SELECT COUNT(*) FROM sessions),(SELECT COUNT(*) FROM messages)", [], |r| {
        Ok(json!({"sessions":r.get::<_,i64>(0)?,"messages":r.get::<_,i64>(1)?}))
    })
}

pub enum Change<'a> {
    Rename(&'a str),
    Pin(bool),
    Archive,
    Delete,
}

/// The owner must verify live leases, admission receipts and media cleanup on deletion.
pub trait Owner {
    fn authorize(&self, id: &str, pinned: bool, action: &Change<'_>) -> bool;
    fn delete_guarded(&self, db: &mut Connection, id: &str) -> Result<bool,String>;
}

pub fn change(
    db: &mut Connection, owner: &impl Owner, reference: &str, action: Change<'_>,
) -> Result<bool,String> {
    if reference.trim().is_empty() {
        return Err("missing session ID".into());
    }
    let id = resolve_session_id(db,reference).map_err(|e| e.to_string())?.ok_or("session not found or ambiguous")?;
    let record = get_session(db,&id).map_err(|e| e.to_string())?.ok_or("session not found")?;
    let pinned = record["pinned"] == true || record["pinned"] == 1;
    if !owner.authorize(&id,pinned,&action) {
        return Err("permission_denied".into());
    }
    match action {
        Change::Rename(title) if title.trim().is_empty() || title.contains(['\n','\r']) => {
            return Err("invalid title".into());
        }
        Change::Rename(title) => set_session_title(db,&id,Some(title)),
        Change::Pin(flag) => set_session_pinned(db,&id,flag),
        Change::Archive if pinned => return Err("pinned session".into()),
        Change::Archive => set_session_archived(db,&id,true).map(|rows| !rows.is_empty()),
        Change::Delete => return owner.delete_guarded(db,&id),
    }.map_err(|e| e.to_string())
}

pub fn prune(
    store: &mut impl SessionMaintenance, days: Option<f64>, source: Option<&str>,
    criteria: &PruneCriteria, media_root: &str, dry_run: bool, confirm: impl FnOnce(u64) -> bool,
) -> Result<u64, &'static str> {
    if days.is_some_and(|n| !n.is_finite() || n < 0.) {
        return Err("invalid age");
    }
    let count = store.count_prune_matches(days,source,criteria,false).map_err(|_| "prune preview failed")?;
    if dry_run || count == 0 {
        return Ok(count);
    }
    if !confirm(count) {
        return Err("cancelled");
    }
    let result = store.prune_sessions(days,source,criteria,true,media_root).map_err(|_| "prune failed")?;
    if result.incomplete { return Err("prune incomplete"); }
    u64::try_from(result.count).map_err(|_| "invalid prune count")
}

/// Keep privacy selection explicit and never emit a partial result after a masking failure.
pub fn export(
    store: &impl SessionMaintenance, ids: &[SessionId], config: &Value, format: &str,
    only: Option<&str>, privacy: Privacy<'_>,
) -> Result<String,String> {
    if !matches!(format,"html"|"json"|"md"|"jsonl") ||
        (only.is_some() && !matches!(format,"md"|"jsonl")) {
        return Err("unsupported export format".into());
    }
    let mut sessions = Vec::new();
    for id in ids {
        let snapshot = load_save_snapshot(store,id,if format == "jsonl" { "md" } else { format },config)?
            .ok_or("session not found")?;
        sessions.push(match privacy {
            Privacy::Redact(mask) => redact_session_data(&snapshot,mask).map_err(|e| e.to_string())?,
            Privacy::ExplicitRaw => snapshot,
        });
    }
    match format {
        "html" => Ok(generate_multi_session_html_export(&sessions)),
        "json" => serde_json::to_string_pretty(&sessions).map_err(|e| e.to_string()),
        _ => render_sessions_export(&sessions,format,only).map_err(str::to_owned),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zero_limit_does_not_touch_schema() {
        let db = Connection::open_in_memory().unwrap();
        let page = list_sessions(&db,&Listing { limit:0, ..Default::default() }).unwrap();
        assert_eq!(page, (vec![],false));
        assert_eq!(stats(None).unwrap()["messages"],0);
    }

    #[test]
    fn reports_actual_counts() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE sessions(id TEXT); CREATE TABLE messages(body TEXT); INSERT INTO sessions VALUES('a')").unwrap();
        assert_eq!(stats(Some(&db)).unwrap(),json!({"sessions":1,"messages":0}));
    }
}
