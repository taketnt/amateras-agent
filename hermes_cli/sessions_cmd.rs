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
        Self {
            source: None,
            all: false,
            pinned: false,
            limit: 20,
        }
    }
}

pub fn list_sessions(
    db: &Connection,
    options: &Listing<'_>,
) -> rusqlite::Result<(Vec<Value>, bool)> {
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
        let mut ids = query
            .query_map(params![source, unfiltered, options.pinned, cap], |r| {
                r.get::<_, String>(0)
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let more = ids.len() > options.limit;
        ids.truncate(options.limit);
        let mut records = get_session_rich_rows_batch(db, &ids, true, true)?;
        let mut rows = Vec::new();
        for id in ids {
            let Some(raw) = records.remove(&id) else {
                continue;
            };
            let mut row = json!({"id":id});
            for key in [
                "source",
                "created_source",
                "model",
                "title",
                "preview",
                "last_active",
                "started_at",
                "pinned",
                "workspace_key",
                "cwd",
                "git_repo_root",
                "profile_name",
            ] {
                row[key] = raw[key].clone();
            }
            row["message_count"] = raw
                .get("message_count")
                .unwrap_or(&raw["row_count"])
                .clone();
            rows.push(row);
        }
        annotate_session_statuses(db, &mut rows);
        Ok((rows, more))
    })
}

pub fn browse(db: &Connection, options: &Listing<'_>) -> rusqlite::Result<Browser> {
    Ok(Browser::new(list_sessions(db, options)?.0))
}

pub fn stats(db: Option<&Connection>) -> rusqlite::Result<Value> {
    let Some(db) = db else {
        return Ok(json!({"sessions":0,"messages":0}));
    };
    db.query_row(
        "SELECT (SELECT COUNT(*) FROM sessions),(SELECT COUNT(*) FROM messages)",
        [],
        |r| Ok(json!({"sessions":r.get::<_,i64>(0)?,"messages":r.get::<_,i64>(1)?})),
    )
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
    fn delete_guarded(&self, db: &mut Connection, id: &str) -> Result<bool, String>;
}

pub fn change(
    db: &mut Connection,
    owner: &impl Owner,
    reference: &str,
    action: Change<'_>,
) -> Result<bool, String> {
    if reference.trim().is_empty() {
        return Err("missing session ID".into());
    }
    let id = resolve_session_id(db, reference)
        .map_err(|e| e.to_string())?
        .ok_or("session not found or ambiguous")?;
    let record = get_session(db, &id)
        .map_err(|e| e.to_string())?
        .ok_or("session not found")?;
    let pinned = record["pinned"] == true || record["pinned"] == 1;
    if !owner.authorize(&id, pinned, &action) {
        return Err("permission_denied".into());
    }
    match action {
        Change::Rename(title) if title.trim().is_empty() || title.contains(['\n', '\r']) => {
            return Err("invalid title".into());
        }
        Change::Rename(title) => set_session_title(db, &id, Some(title)),
        Change::Pin(flag) => set_session_pinned(db, &id, flag),
        Change::Archive if pinned => return Err("pinned session".into()),
        Change::Archive => set_session_archived(db, &id, true).map(|rows| !rows.is_empty()),
        Change::Delete => return owner.delete_guarded(db, &id),
    }
    .map_err(|e| e.to_string())
}

pub fn prune(
    store: &mut impl SessionMaintenance,
    days: Option<f64>,
    source: Option<&str>,
    criteria: &PruneCriteria,
    media_root: &str,
    dry_run: bool,
    confirm: impl FnOnce(u64) -> bool,
) -> Result<u64, &'static str> {
    if days.is_some_and(|n| !n.is_finite() || n < 0.) {
        return Err("invalid age");
    }
    let count = store
        .count_prune_matches(days, source, criteria, false)
        .map_err(|_| "prune preview failed")?;
    if dry_run || count == 0 {
        return Ok(count);
    }
    if !confirm(count) {
        return Err("cancelled");
    }
    let result = store
        .prune_sessions(days, source, criteria, true, media_root)
        .map_err(|_| "prune failed")?;
    if result.incomplete {
        return Err("prune incomplete");
    }
    u64::try_from(result.count).map_err(|_| "invalid prune count")
}

/// Keep privacy selection explicit and never emit a partial result after a masking failure.
pub fn export(
    store: &impl SessionMaintenance,
    ids: &[SessionId],
    config: &Value,
    format: &str,
    only: Option<&str>,
    privacy: Privacy<'_>,
) -> Result<String, String> {
    if !matches!(format, "html" | "json" | "md" | "jsonl")
        || (only.is_some() && !matches!(format, "md" | "jsonl"))
    {
        return Err("unsupported export format".into());
    }
    let mut sessions = Vec::new();
    for id in ids {
        let snapshot = load_save_snapshot(
            store,
            id,
            if format == "jsonl" { "md" } else { format },
            config,
        )?
        .ok_or("session not found")?;
        sessions.push(match privacy {
            Privacy::Redact(mask) => {
                redact_session_data(&snapshot, mask).map_err(|e| e.to_string())?
            }
            Privacy::ExplicitRaw => snapshot,
        });
    }
    match format {
        "html" => Ok(generate_multi_session_html_export(&sessions)),
        "json" => serde_json::to_string_pretty(&sessions).map_err(|e| e.to_string()),
        _ => render_sessions_export(&sessions, format, only).map_err(str::to_owned),
    }
}

struct LocalOperator;
impl Owner for LocalOperator {
    fn authorize(&self, _: &str, _: bool, action: &Change<'_>) -> bool {
        matches!(action, Change::Rename(_) | Change::Pin(_))
    }
    fn delete_guarded(&self, _: &mut Connection, _: &str) -> Result<bool, String> {
        Err("deletion requires the session owner".into())
    }
}

fn clean(value: &str) -> String {
    value
        .chars()
        .filter(|c| {
            !c.is_control() && !matches!(*c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
        })
        .collect()
}

fn mutate(db: &mut Connection, action: &str, args: &Value) -> Result<String, String> {
    if action == "rename" {
        let id = args["session_id"].as_str().ok_or("missing session ID")?;
        let title = args["title"]
            .as_array()
            .ok_or("missing title")?
            .iter()
            .map(|v| v.as_str().ok_or("invalid title"))
            .collect::<Result<Vec<_>, _>>()?
            .join(" ");
        if clean(&title) != title || title.trim().is_empty() {
            return Err("invalid session title".into());
        }
        if !change(db, &LocalOperator, id, Change::Rename(&title))? {
            return Err("title not changed".into());
        }
        return Ok(format!("Session '{}' renamed to: {title}", clean(id)));
    }
    if !matches!(action, "pin" | "unpin") {
        return Err("unknown session mutation".into());
    }
    let pin = action == "pin";
    let ids = args["session_ids"]
        .as_array()
        .filter(|v| !v.is_empty())
        .ok_or("missing session IDs")?;
    let mut lines = Vec::new();
    let mut failed = false;
    for id in ids {
        let id = id.as_str().ok_or("invalid session ID")?;
        match change(db, &LocalOperator, id, Change::Pin(pin)) {
            Ok(changed) => {
                let status = match (pin, changed) {
                    (true, true) => "Pinned",
                    (false, true) => "Unpinned",
                    (true, false) => "Already pinned",
                    (false, false) => "Already unpinned",
                };
                lines.push(format!("{status} session '{}'", clean(id)));
            }
            Err(e) => {
                failed = true;
                lines.push(format!("{}: {}", clean(id), clean(&e)));
            }
        }
    }
    let out = lines.join("\n");
    if failed {
        Err(out)
    } else {
        Ok(out)
    }
}

fn observations(
    db: Option<&Connection>,
    action: &str,
    args: &Value,
    interactive: bool,
) -> Result<String, String> {
    use super::sessions_cmd_browse::{format_row, Outcome};
    use std::io::{self, Write};
    if action == "stats" {
        let counts = stats(db).map_err(|e| e.to_string())?;
        return Ok(format!(
            "Sessions: {}\nMessages: {}",
            counts["sessions"], counts["messages"]
        ));
    }
    let pinned = action == "pinned";
    let limit = if pinned {
        usize::MAX
    } else {
        usize::try_from(match args.get("limit") {
            Some(n) if !n.is_null() => n.as_u64().ok_or("expected a nonnegative limit")?,
            _ if action == "browse" => 500,
            _ => 20,
        })
        .map_err(|_| "invalid limit")?
    };
    let options = Listing {
        source: args["source"].as_str(),
        all: args["all"] == true,
        pinned,
        limit,
    };
    let (mut rows, more) = match db {
        Some(db) => list_sessions(db, &options).map_err(|e| e.to_string())?,
        None => (vec![], false),
    };
    if let Some(filter) = args["workspace"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let needle = filter.to_lowercase();
        rows.retain(|r| {
            ["workspace_key", "git_repo_root", "cwd"]
                .iter()
                .filter_map(|k| r[*k].as_str())
                .find(|s| !s.is_empty())
                .is_some_and(|s| s.to_lowercase().contains(&needle))
        });
    }
    if pinned && args["json"] == true {
        for row in &mut rows {
            if let Some(map) = row.as_object_mut() {
                map.retain(|key, _| {
                    matches!(
                        key.as_str(),
                        "id" | "title" | "source" | "last_active" | "message_count"
                    )
                });
            }
        }
        return serde_json::to_string_pretty(&rows).map_err(|e| e.to_string());
    }
    if rows.is_empty() {
        return Ok((if pinned {
            "No pinned sessions."
        } else {
            "No matching sessions."
        })
        .into());
    }
    let mut lines = Vec::new();
    for (i, row) in rows.iter().enumerate() {
        let at = row["last_active"]
            .as_f64()
            .map(crate::cron::jobs_time::utc_iso)
            .unwrap_or_default();
        let rendered = format_row(row, 100, at.get(..10).unwrap_or("-"));
        let full = row["id"].as_str().unwrap_or_default();
        let suffix = if full.chars().count() > 18 {
            format!("  [{}]", clean(full))
        } else {
            String::new()
        };
        lines.push(format!("{:>3}. {}{suffix}", i + 1, clean(&rendered)));
    }
    if more {
        lines.push("More sessions available. Increase --limit to show them.".into());
    }
    let output = lines.join("\n");
    if action != "browse" || !interactive {
        return Ok(output);
    }
    eprintln!("{output}");
    let browser = Browser::new(rows);
    loop {
        eprint!("Session number (q to cancel): ");
        io::stderr().flush().map_err(|e| e.to_string())?;
        let mut input = String::new();
        io::stdin()
            .read_line(&mut input)
            .map_err(|e| e.to_string())?;
        match browser.fallback_picker(&input) {
            Outcome::Cancelled => return Ok(String::new()),
            Outcome::Selected(id) => return Ok(json!({"session_id":id}).to_string()),
            _ => eprintln!("Invalid selection"),
        }
    }
}

fn execute_at(home: &std::path::Path, args: &Value, interactive: bool) -> Result<String, String> {
    use crate::persistence::sqlite::conversation::sessions::{connect, APP_ID};
    use rusqlite::OpenFlags;
    let action =
        args["sessions_action"]
            .as_str()
            .unwrap_or(if interactive { "browse" } else { "list" });
    let write = matches!(action, "pin" | "unpin" | "rename");
    if !write && !matches!(action, "list" | "browse" | "pinned" | "stats") {
        return Err("session operation is not connected to the local CLI".into());
    }
    if !home.is_absolute() || home.is_symlink() {
        return Err("invalid profile home".into());
    }
    let path = home.join("state.db");
    if path.is_symlink() {
        return Err("refusing linked state database".into());
    }
    if !path.try_exists().map_err(|e| e.to_string())? {
        if write {
            return Err("session not found".into());
        }
        return observations(None, action, args, interactive);
    }
    if !path.is_file() {
        return Err("invalid state database".into());
    }
    if write {
        return mutate(&mut connect(&path, false)?, action, args);
    }
    crate::persistence::core::io_guard::check_storage_io("open database")?;
    let path = crate::amateras_constants::resolve_parent(&path)?;
    let db = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )
    .map_err(|e| e.to_string())?;
    db.execute_batch("PRAGMA trusted_schema=OFF; PRAGMA query_only=ON;")
        .map_err(|e| e.to_string())?;
    let app: i64 = db
        .query_row("PRAGMA application_id", [], |r| r.get(0))
        .map_err(|e| e.to_string())?;
    let version: i64 = db
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .map_err(|e| e.to_string())?;
    if app != APP_ID || !(1..=3).contains(&version) {
        return Err("unsupported Amateras session database".into());
    }
    observations(Some(&db), action, args, interactive)
}

pub fn run(words: &[&str]) -> Result<String, (i32, String)> {
    use super::subcommands::{_shared::Parsed, sessions};
    use std::io::IsTerminal;
    let argv = std::iter::once("sessions")
        .chain(words.iter().copied())
        .collect::<Vec<_>>();
    match sessions::parse(&argv).map_err(|e| (2, e))? {
        Parsed::Help(text) => Ok(text),
        Parsed::Args(args) => {
            let home = crate::amateras_constants::get_amateras_home().map_err(|e| (1, e))?;
            let interactive = std::io::stdin().is_terminal() && std::io::stdout().is_terminal();
            execute_at(&home, &args, interactive).map_err(|e| (1, e))
        }
    }
}

pub const ORDERED_FILTER_ARGS: &[&str] = &[
    "older_than",
    "newer_than",
    "before",
    "after",
    "source",
    "title",
    "end_reason",
    "cwd",
    "min_messages",
    "max_messages",
    "model",
    "provider",
    "user",
    "chat_id",
    "chat_type",
    "branch",
    "min_tokens",
    "max_tokens",
    "min_cost",
    "max_cost",
    "min_tool_calls",
    "max_tool_calls",
];

pub fn lookup_backfill_labels(key: &str) -> Option<&'static str> {
    match key {
        "backfill" => Some("Rebuilding index"),
        _ => None,
    }
}

pub fn matches_held_store_actions(value: &str) -> bool {
    matches!(value, "optimize" | "optimize-storage" | "prune")
}

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        id,
        messages || [],
    }
    Function {
        name,
    }
    Info {
        copied_rows || 0,
        elapsed => 0,
        estimated_bytes => 0,
        indexed => 0,
        paced,
        percent => 0,
        phase,
        size_bytes => 0,
        source_rows,
        table_count => 0,
        table_index => 0,
    }
    Item {
        function,
    }
    Result {
        ok,
        reason => "unknown",
        vacuum_skipped,
        vacuumed,
    }
}

pub const NEVER_ACTIVE_DEFAULT_DAYS: f64 = 30.0;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Last {
        phase,
        total => 0,
    }
    RawData {
        segments,
    }
    Report {
        backup_path,
        best_effort,
        complete,
        error,
        recoverable,
        repaired,
        strategy,
        verification => {},
        verified,
    }
}

crate::native::inputs::required! {
    Filters {
        include_pinned,
    }
    Finding {
        id,
        prompt_chars,
        reason,
    }
    Report {
        backup_path,
    }
    Segment {
        id,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Counts {
        messages || 0,
        sessions || 0,
    }
    Pin {
        tools,
    }
    Segment {
        id,
        messages || [],
    }
}

crate::native::inputs::assign! {
    Filters {
        set_archived ["archived"],
        set_include_open ["include_open"] => true,
        set_include_pinned ["include_pinned"],
        set_lineage_tips_only ["lineage_tips_only"],
    }
}

crate::native::inputs::checks! {
    Report {
        has_backup_path ["backup_path"] truthy,
        has_best_effort ["best_effort"] truthy,
        has_complete ["complete"] truthy,
        has_repaired ["repaired"] truthy,
    }
    Result {
        has_ok ["ok"] truthy,
        vacuum_skipped_is_in_use ["vacuum_skipped"] eq => "in_use",
        vacuumed_is_false ["vacuumed"] eq => false,
    }
}

#[cfg(test)]
mod cli_tests {
    use super::*;
    #[test]
    fn absent_store_is_not_created_by_listing() {
        let home = std::env::temp_dir().join(format!("amateras-missing-{}", std::process::id()));
        assert_eq!(
            execute_at(
                &home,
                &json!({"sessions_action":"pinned","json":true}),
                false
            )
            .unwrap(),
            "[]"
        );
        assert!(!home.join("state.db").exists());
    }

    #[test]
    fn local_store_roundtrip() {
        let dir = std::env::temp_dir().join(format!(
            "amateras-sessions-{}-{}",
            std::process::id(),
            crate::cron::jobs_time::now_epoch()
        ));
        std::fs::create_dir(&dir).unwrap();
        let home = dir.canonicalize().unwrap();
        drop(
            crate::agent::session_persistence::Session::open(&home.join("state.db"), "demo", true)
                .unwrap(),
        );
        execute_at(
            &home,
            &json!({"sessions_action":"rename","session_id":"demo","title":["test","title"]}),
            false,
        )
        .unwrap();
        execute_at(
            &home,
            &json!({"sessions_action":"pin","session_ids":["demo"]}),
            false,
        )
        .unwrap();
        let data = execute_at(
            &home,
            &json!({"sessions_action":"pinned","json":true}),
            false,
        )
        .unwrap();
        let rows: Value = serde_json::from_str(&data).unwrap();
        assert_eq!(rows[0]["title"], "test title");
        assert!(rows[0].get("preview").is_none());
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zero_limit_does_not_touch_schema() {
        let db = Connection::open_in_memory().unwrap();
        let page = list_sessions(
            &db,
            &Listing {
                limit: 0,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(page, (vec![], false));
        assert_eq!(stats(None).unwrap()["messages"], 0);
    }

    #[test]
    fn reports_actual_counts() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE sessions(id TEXT); CREATE TABLE messages(body TEXT); INSERT INTO sessions VALUES('a')").unwrap();
        assert_eq!(
            stats(Some(&db)).unwrap(),
            json!({"sessions":1,"messages":0})
        );
    }
}
