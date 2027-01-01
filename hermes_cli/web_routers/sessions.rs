use crate::hermes_cli::web_server::{Kind, Param, Route};
pub const LIST_ROUTER: &[Route] = &[Route::new("GET", "/api/sessions", "get_sessions")
    .router("sessions")
    .params(&[
        Param::new("limit", Kind::Int, false)
            .fallback("20")
            .range(0, 100),
        Param::new("offset", Kind::Int, false)
            .fallback("0")
            .range(0, i64::MAX),
        Param::new("min_messages", Kind::Int, false).fallback("0"),
        Param::new("archived", Kind::Str, false).fallback("exclude"),
        Param::new("order", Kind::Str, false).fallback("created"),
        Param::new("source", Kind::Str, false),
        Param::new("sources", Kind::Str, false),
        Param::new("exclude_sources", Kind::Str, false),
        Param::new("cwd_prefix", Kind::Str, false),
        Param::new("full", Kind::Bool, false).fallback("false"),
        Param::new("profile", Kind::Str, false),
    ])];
pub const SEARCH_ROUTER: &[Route] = &[Route::new("GET", "/api/sessions/search", "search_sessions")
    .router("sessions")
    .params(&[
        Param::new("q", Kind::Str, false).fallback(""),
        Param::new("limit", Kind::Int, false).fallback("20"),
        Param::new("profile", Kind::Str, false),
        Param::new("source", Kind::Str, false),
        Param::new("sources", Kind::Str, false),
        Param::new("exclude_sources", Kind::Str, false),
    ])];
pub const MANAGE_ROUTER: &[Route] = &[
    Route::new(
        "POST",
        "/api/sessions/bulk-delete",
        "bulk_delete_sessions_endpoint",
    )
    .router("sessions")
    .body("BulkDeleteSessions", true),
    Route::new("POST", "/api/sessions/import", "import_sessions_endpoint").router("sessions"),
    Route::new(
        "GET",
        "/api/sessions/empty/count",
        "count_empty_sessions_endpoint",
    )
    .router("sessions")
    .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new(
        "DELETE",
        "/api/sessions/empty",
        "delete_empty_sessions_endpoint",
    )
    .router("sessions")
    .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("GET", "/api/sessions/stats", "get_session_stats")
        .router("sessions")
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("GET", "/api/sessions/{session_id}", "get_session_detail")
        .router("sessions")
        .params(&[
            Param::new("session_id", Kind::Str, true),
            Param::new("profile", Kind::Str, false),
        ]),
    Route::new(
        "GET",
        "/api/sessions/{session_id}/mutation-snapshot",
        "get_session_mutation_snapshot",
    )
    .router("sessions")
    .params(&[
        Param::new("session_id", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
    ]),
    Route::new(
        "GET",
        "/api/sessions/{session_id}/latest-descendant",
        "get_session_latest_descendant",
    )
    .router("sessions")
    .params(&[
        Param::new("session_id", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
    ]),
    Route::new(
        "GET",
        "/api/sessions/{session_id}/messages",
        "get_session_messages",
    )
    .router("sessions")
    .params(&[
        Param::new("session_id", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
        Param::new("limit", Kind::Int, false).range(0, i64::MAX),
        Param::new("offset", Kind::Int, false)
            .fallback("0")
            .range(0, i64::MAX),
        Param::new("order", Kind::Str, false),
        Param::new("include_compacted", Kind::Bool, false).fallback("false"),
        Param::new("inline_images", Kind::Bool, false).fallback("true"),
        Param::new("tool_preview_chars", Kind::Int, false).range(1, 65536),
        Param::new("before_cursor", Kind::Str, false),
    ]),
    Route::new(
        "GET",
        "/api/sessions/{session_id}/timeline",
        "get_session_timeline",
    )
    .router("sessions")
    .params(&[
        Param::new("session_id", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
        Param::new("limit", Kind::Int, false)
            .fallback("500")
            .range(1, 500),
        Param::new("after_row_id", Kind::Int, false)
            .fallback("0")
            .range(0, i64::MAX),
    ]),
    Route::new(
        "GET",
        "/api/sessions/{session_id}/messages/around",
        "get_session_messages_around",
    )
    .router("sessions")
    .params(&[
        Param::new("session_id", Kind::Str, true),
        Param::new("row_id", Kind::Int, true).range(1, i64::MAX),
        Param::new("profile", Kind::Str, false),
        Param::new("limit", Kind::Int, false)
            .fallback("120")
            .range(1, 120),
        Param::new("tool_preview_chars", Kind::Int, false).range(1, 65536),
    ]),
    Route::new(
        "GET",
        "/api/sessions/{session_id}/messages/{message_id}",
        "get_session_message",
    )
    .router("sessions")
    .params(&[
        Param::new("session_id", Kind::Str, true),
        Param::new("message_id", Kind::Int, true),
        Param::new("profile", Kind::Str, false),
        Param::new("inline_images", Kind::Bool, false).fallback("true"),
    ]),
    Route::new(
        "DELETE",
        "/api/sessions/{session_id}",
        "delete_session_endpoint",
    )
    .router("sessions")
    .params(&[
        Param::new("session_id", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
        Param::new("request_id", Kind::Str, false),
        Param::new("expected_revision", Kind::Int, false),
        Param::new("expected_generation", Kind::Int, false),
        Param::new("keep_pinned", Kind::Bool, false).fallback("false"),
    ]),
    Route::new(
        "POST",
        "/api/sessions/owner-backfill",
        "backfill_session_owner_profiles",
    )
    .router("sessions")
    .body("SessionOwnerBackfill", true),
    Route::new(
        "PATCH",
        "/api/sessions/{session_id}",
        "rename_session_endpoint",
    )
    .router("sessions")
    .body("SessionRename", true)
    .params(&[Param::new("session_id", Kind::Str, true)]),
    Route::new(
        "GET",
        "/api/sessions/{session_id}/export",
        "export_session_endpoint",
    )
    .router("sessions")
    .params(&[
        Param::new("session_id", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
    ]),
    Route::new("POST", "/api/sessions/prune", "prune_sessions_endpoint")
        .router("sessions")
        .body("SessionPrune", true),
];

pub const ORDERED_PRUNE_ROW_KEYS: &[&str] = &[
    "id",
    "source",
    "title",
    "model",
    "started_at",
    "last_active",
    "message_count",
];

pub const ORDERED_PRUNE_STR_FILTERS: &[&str] = &[
    "source",
    "title_like",
    "end_reason",
    "cwd_prefix",
    "model_like",
    "provider",
    "user_id",
    "chat_id",
    "chat_type",
    "branch_like",
];

pub const ORDERED_PRUNE_NUM_FILTERS: &[&str] = &[
    "min_messages",
    "max_messages",
    "min_tokens",
    "max_tokens",
    "min_cost",
    "max_cost",
    "min_tool_calls",
    "max_tool_calls",
];

crate::native::inputs::fields! {
    Message {
        content,
        display_kind,
        role,
        tool_calls,
    }
}

pub const SESSION_IMPORT_MAX_BYTES: usize = 25 * 1024 * 1024;

crate::native::inputs::fields! {
    @module runtime_inputs;
    DisplayView {
        content,
    }
}

crate::native::inputs::required! {
    Deleted {
        deleted,
    }
    Info {
        repo_root,
    }
    Message {
        content,
    }
    ProjectedCompaction {
        content,
    }
    Result {
        deleted,
        messages,
    }
    Row {
        last_active,
    }
    Session {
        ended_at,
        profile,
        turn_started_at,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Encoded {
        sa ["_sa"],
    }
    Row {
        last_active ["last_active"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Call {
        function,
        id || "",
    }
    Fn {
        arguments,
        name || "",
    }
    Info {
        repo_root,
    }
    Projected {
        display_kind,
    }
    Result {
        deleted_ids,
    }
    Row {
        ended_at,
        started_at,
    }
    Session {
        cwd || "",
    }
}

crate::native::inputs::edits! {
    Projected {
        pop_display_kind remove ["display_kind"] => null,
    }
}

crate::native::inputs::assign! {
    Out {
        set_by_source ["by_source"],
    }
    Pagination {
        set_has_more ["has_more"],
        set_next_cursor ["next_cursor"],
    }
    Payload {
        set_id ["id"],
        set_is_default_profile ["is_default_profile"],
        set_lineage_root ["lineage_root"],
        set_profile ["profile"],
        set_project_membership ["project_membership"],
        set_session_id ["session_id"],
    }
    Projected {
        set_display_content ["display_content"],
        set_display_kind ["display_kind"] => "hidden",
    }
    Result {
        set_messages ["messages"],
    }
    Session {
        set_continuation_kind ["continuation_kind"] => "compression",
        set_git_repo_root ["git_repo_root"],
        set_is_active ["is_active"],
        set_is_default_profile ["is_default_profile"],
        set_profile ["profile"],
        set_scheduler_owned ["scheduler_owned"],
        set_show_subagents ["show_subagents"],
        set_turn_started_at ["turn_started_at"] => null,
    }
}

crate::native::inputs::checks! {
    Message {
        content_is_not_null ["content"] ne => null,
        has_display_kind ["display_kind"] truthy,
        role_is_not_user ["role"] ne => "user",
        role_is_user ["role"] eq => "user",
    }
    Projected {
        has_display_kind ["display_kind"] truthy,
    }
    Session {
        source_is_cron ["source"] eq => "cron",
    }
}

crate::native::inputs::normalized! {
    Session {
        cwd_strip ["cwd"] trim false true => "",
        source_strip_lower ["source"] trim_lower true true => "",
    }
}

use crate::hermes_cli::{
    dashboard_auth::base::Source,
    web_deps::{Host, Invocation},
    web_server_profiles::serving_profile_name,
};
use crate::persistence::{
    conversation::{
        lineage::LineageRepository,
        search::{SearchMessagesOptions, MAX_SEARCH_QUERY_CHARS},
    },
    core::identity::SessionId,
    sqlite::conversation::{
        _store::{search, sql_common},
        lineage::SQLiteLineageRepository,
    },
};
use rusqlite::Connection;
use serde_json::{json, Value};
use std::collections::HashSet;

pub(crate) struct SearchQuery {
    pub text: String,
    pub limit: usize,
    include: Vec<String>,
    exclude: Vec<String>,
}
impl SearchQuery {
    pub(crate) fn parse(call: &Invocation<'_>, profile: &str) -> Result<Self, u16> {
        let args = call.arguments()?;
        if serving_profile_name(args["profile"].as_str(), profile) != profile {
            return Err(403);
        }
        let text = args["q"].as_str().unwrap_or_default().trim();
        if text.chars().count() > MAX_SEARCH_QUERY_CHARS as usize {
            return Err(422);
        }
        let csv = |key: &str| {
            args[key]
                .as_str()
                .unwrap_or_default()
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .collect::<Vec<_>>()
        };
        let include = match args["source"].as_str().filter(|s| !s.is_empty()) {
            Some(source) => vec![source.into()],
            None => csv("sources"),
        };
        let limit = args["limit"]
            .as_i64()
            .filter(|&n| n != 0)
            .unwrap_or(20)
            .clamp(1, 100) as usize;
        Ok(Self {
            text: text.to_owned(),
            limit,
            include,
            exclude: csv("exclude_sources"),
        })
    }
    pub(crate) fn allows(&self, source: &str) -> bool {
        (self.include.is_empty() || self.include.iter().any(|s| s == source))
            && !self.exclude.iter().any(|s| s == source)
    }
    pub(crate) fn words(&self) -> Vec<String> {
        let mut words = vec![];
        for (i, part) in self.text.split('"').enumerate() {
            if i % 2 == 1 {
                if !part.trim().is_empty() {
                    words.push(format!("\"{}\"", part.trim()))
                }
            } else {
                for token in part.split_whitespace() {
                    let stem = token.trim_end_matches('*');
                    if !stem.is_empty() {
                        words.push(format!("{stem}*"))
                    }
                }
            }
        }
        words
    }
}

/// Only fields intended for the session picker leave the store.
pub(crate) fn search_result(
    doc: &Value,
    root: &str,
    profile: &str,
    now: f64,
    snippet: &str,
    role: Option<&str>,
) -> Value {
    let last = doc["last_active"]
        .as_f64()
        .or_else(|| doc["started_at"].as_f64());
    let mut row = json!({"id":doc["id"],"session_id":doc["id"],"lineage_root":root,
        "profile":profile,"is_default_profile":profile=="default",
        "session_started":doc["started_at"],"last_active":last,
        "is_active":doc["ended_at"].is_null()&&last.is_some_and(|t|now-t<300.),
        "snippet":snippet.chars().take(400).collect::<String>(),"role":role,
        "archived":doc["archived"]==true||doc["archived"]==1});
    for k in [
        "source",
        "model",
        "title",
        "started_at",
        "ended_at",
        "parent_session_id",
    ] {
        row[k] = doc[k].clone()
    }
    for k in [
        "message_count",
        "tool_call_count",
        "input_tokens",
        "output_tokens",
    ] {
        row[k] = doc[k].as_u64().unwrap_or_default().into();
    }
    row["preview"] = json!(doc["preview"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(|s| s.chars().take(200).collect::<String>()));
    row
}

pub struct SessionSearch<'a> {
    pub db: &'a Connection,
    pub profile: &'a str,
    pub now: f64,
}
impl Host for SessionSearch<'_> {
    fn authorize(&self, call: &Invocation<'_>) -> bool {
        call.request.route.operation == "search_sessions"
            && call.principal.is_some_and(|p| {
                p.valid()
                    && matches!(p.source, Source::Session | Source::Native | Source::Bearer)
                    && p.profile.as_deref().is_none_or(|s| s == self.profile)
            })
    }
    fn invoke(&self, call: Invocation<'_>) -> Result<Value, u16> {
        if !self.authorize(&call) {
            return Err(403);
        }
        let query = SearchQuery::parse(&call, self.profile)?;
        if query.text.is_empty() {
            return Ok(json!({"results":[]}));
        }
        sql_common::in_one_read(self.db, |_| self.search(&query)).map_err(|_| 503)
    }
}
impl SessionSearch<'_> {
    fn search(&self, q: &SearchQuery) -> rusqlite::Result<Value> {
        let db = self.db;
        let repository = SQLiteLineageRepository::new(db);
        let mut roots = HashSet::new();
        let mut results = Vec::new();
        let last = sql_common::sql_session_last_active("s");
        let mut attrs = String::new();
        let mut columns = db.prepare("SELECT name FROM pragma_table_info('sessions')")?;
        let available = columns
            .query_map([], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<HashSet<_>>>()?;
        for key in ["tool_call_count", "input_tokens", "output_tokens"] {
            if available.contains(key) {
                attrs.push_str(&format!(",'{key}',s.{key}"))
            }
        }
        let mut details=db.prepare(&format!("SELECT json_object('id',s.id,'title',s.title,'source',s.source,
            'model',s.model,'started_at',s.started_at,'ended_at',s.ended_at,'last_active',{last},
            'archived',s.archived,'message_count',s.row_count,'parent_session_id',s.parent_session_id,
            'preview',(SELECT substr(json_extract(m.body,'$.content'),1,200) FROM messages m
              WHERE m.session_id=s.id AND json_valid(m.body) AND json_extract(m.body,'$.role')='user'
              AND coalesce(json_extract(m.body,'$.display_kind'),'')!='hidden'
              AND coalesce(json_extract(m.body,'$.display_metadata.model_only'),0)=0
              AND json_type(m.body,'$.content')='text' ORDER BY m.rowid LIMIT 1){attrs})
            FROM sessions s WHERE s.id=? AND s.hidden=0 AND s.archived IN (0,1)"))?;
        let mut add =
            |id: &str, hit: Option<(&str, Option<&str>)>, title: bool| -> rusqlite::Result<bool> {
                let lineage = sql_common::resume_lineage_ids(db, id)?;
                let root = &lineage[0];
                if roots.contains(root) {
                    return Ok(false);
                }
                let tip = repository.tip(SessionId(id.to_owned()))?.0;
                let mut rows = details.query([&tip])?;
                let Some(row) = rows.next()? else {
                    return Ok(false);
                };
                let doc: Value = serde_json::from_str(&row.get::<_, String>(0)?)
                    .map_err(|_| rusqlite::Error::InvalidQuery)?;
                if !q.allows(doc["source"].as_str().unwrap_or_default()) {
                    return Ok(false);
                }
                let fallback = if title {
                    format!("Session title matched: {}", q.text)
                } else {
                    format!("Session ID: {id}")
                };
                let preview = doc["preview"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(&fallback);
                let (snippet, role) = hit.unwrap_or((preview, None));
                results.push(search_result(
                    &doc,
                    root,
                    self.profile,
                    self.now,
                    snippet,
                    role,
                ));
                roots.insert(root.clone());
                Ok(roots.len() >= q.limit)
            };
        // Direct IDs outrank message hits, which outrank titles.
        for title in [false, true] {
            if title {
                let options = SearchMessagesOptions {
                    limit: (q.limit * 5).max(50) as i64,
                    source_filter: (!q.include.is_empty()).then(|| q.include.clone()),
                    exclude_sources: (!q.exclude.is_empty()).then(|| q.exclude.clone()),
                    fields: Some(vec!["session_id".into(), "role".into(), "snippet".into()]),
                    ..Default::default()
                };
                for hit in search::search_messages(db, &q.words().join(" "), &options)? {
                    if let Some(id) = hit.session_id {
                        let eligible: bool = db.query_row(
                            "SELECT hidden=0 AND archived IN (0,1) FROM sessions WHERE id=?",
                            [&id.0],
                            |r| r.get(0),
                        )?;
                        if eligible
                            && add(
                                &id.0,
                                Some((
                                    hit.snippet.as_deref().unwrap_or_default(),
                                    hit.role.as_deref(),
                                )),
                                false,
                            )?
                        {
                            return Ok(json!({"results":results}));
                        }
                    }
                }
            }
            let field = if title { "s.title" } else { "s.id" };
            let mut stmt = db.prepare(&format!(
                "SELECT s.id,s.source FROM sessions s WHERE s.hidden=0
                AND s.archived IN (0,1) AND instr(lower({field}),lower(?1))>0
                ORDER BY s.id=?1 DESC,{last} DESC,s.id"
            ))?;
            let mut candidates = stmt.query([&q.text])?;
            while let Some(row) = candidates.next()? {
                if q.allows(
                    row.get::<_, Option<String>>(1)?
                        .as_deref()
                        .unwrap_or_default(),
                ) && add(&row.get::<_, String>(0)?, None, title)?
                {
                    return Ok(json!({"results":results}));
                }
            }
        }
        Ok(json!({"results":results}))
    }
}

use crate::{
    gateway::platforms::api_server_store::{message_response, transcript_read},
    hermes_cli::web_server_sessions::{History, Response, Storage},
    persistence::sqlite::conversation::_store::{timeline, transcript_paging},
};

/// Read-only session routes for a single profile. The connection belongs
/// to the host; no path is constructed from request data.
pub struct SessionHistory<'a> {
    pub db: &'a Connection,
    pub profile: &'a str,
    pub now: f64,
}

fn public_message(row: &Value, inline: bool) -> Option<Value> {
    if row["display_kind"] == "hidden"
        || row["display_metadata"]["model_only"] == true
        || row["display_metadata"]["model_only"] == 1
        || row["display_metadata"]["compaction_inflight_task_restatement"] == true
    {
        return None;
    }
    if row["_compressed_summary"] == true || row["_compressed_summary"] == 1 {
        return None;
    }
    let mut out = message_response(row);
    if row["_content_truncated"] == true {
        for key in ["content_truncated", "content_chars", "content_bytes"] {
            out[key] = row[format!("_{key}")].clone();
        }
    }
    if out["display_kind"] == "hidden" {
        return None;
    }
    if !inline && out["content"].is_array() {
        out["content"] = timeline::flatten(&out["content"]).into();
    }
    Some(out)
}

fn project_page(rows: &[Value], inline: bool) -> Vec<Value> {
    rows.iter()
        .filter_map(|row| public_message(row, inline))
        .collect()
}
fn tagged(mut payload: Value, sid: &str, profile: &str) -> Value {
    payload["session_id"] = sid.into();
    payload["profile"] = profile.into();
    payload
}
impl History<'_> {
    fn page(&self, id: &str, args: &Value) -> Response {
        let read = transcript_read(args).map_err(|_| 400u16)?;
        let page =
            transcript_paging::get_messages_page(self.db, id, &read).map_err(|e| match e {
                rusqlite::Error::InvalidQuery if read.before_cursor.is_some() => 400u16,
                _ => 503,
            })?;
        let mut messages = project_page(&page.rows, args["inline_images"] != false);
        if !read.include_lineage
            || sql_common::resume_lineage_ids(self.db, id)
                .available()?
                .len()
                == 1
        {
            for row in &mut messages {
                row["session_id"] = id.into()
            }
        }
        let mut pagination = json!({"limit":read.limit,"offset":read.offset,
            "order":if read.latest{"latest"}else{"oldest"},"returned":messages.len()});
        if read.latest {
            pagination["has_more"] = page.has_more.into();
            pagination["next_cursor"] = json!(page
                .next_cursor
                .map(|c| c.encode())
                .transpose()
                .map_err(|_| 503u16)?);
        }
        Ok(json!({"messages":messages,"pagination":pagination}))
    }

    fn single(&self, id: &str, args: &Value) -> Response {
        let wanted = args["message_id"]
            .as_i64()
            .filter(|n| *n > 0)
            .ok_or(404u16)?;
        let ids = sql_common::resume_lineage_ids(self.db, id).available()?;
        let set = crate::persistence::sqlite::conversation::_store::lineage_tail::lineage_rows(
            self.db, &ids, true,
        )
        .available()?;
        let row = set
            .rows
            .iter()
            .find(|r| r["_row_id"] == wanted)
            .and_then(|r| public_message(r, args["inline_images"] != false))
            .ok_or(404u16)?;
        Ok(json!({"message":row}))
    }

    // The JSON host returns one document. Bound retained data and use
    // keyset reads so large sessions do not incur growing OFFSET scans.
    fn export(&self, id: &str) -> Response {
        let mut document = self.detail(id)?;
        let mut messages = vec![];
        let mut budget = 16usize * 1024 * 1024;
        let mut after = 0i64;
        let mut stmt=self.db.prepare("SELECT rowid,body FROM messages WHERE session_id=? AND rowid>? ORDER BY rowid LIMIT 500").available()?;
        loop {
            let mut rows = stmt.query(rusqlite::params![id, after]).available()?;
            let mut n = 0;
            while let Some(row) = rows.next().available()? {
                n += 1;
                after = row.get(0).available()?;
                let bytes = row.get_ref(1).available()?.as_bytes().map_err(|_| 503u16)?;
                budget = budget.checked_sub(bytes.len()).ok_or(413u16)?;
                let mut message: Value = serde_json::from_slice(bytes).map_err(|_| 503u16)?;
                if !message.is_object() {
                    return Err(503);
                }
                message["_row_id"] = after.into();
                message["session_id"] = id.into();
                if let Some(mut wire) = public_message(&message, true) {
                    for key in ["active", "compacted"] {
                        if let Some(flag) = message.get(key) {
                            wire[key] = flag.clone()
                        }
                    }
                    messages.push(wire)
                }
            }
            if n < 500 {
                break;
            }
        }
        document["messages"] = messages.into();
        Ok(document)
    }
    fn read(&self, op: &str, args: &Value) -> Response {
        let sid = args["session_id"].as_str().unwrap_or_default();
        match op {
            "get_sessions" => return self.list(args),
            "get_session_stats" => return self.stats(),
            "count_empty_sessions_endpoint" => return self.empty(),
            "get_session_mutation_snapshot" => return self.snapshot(sid),
            _ => {}
        }
        let exact = matches!(op, "get_session_timeline" | "get_session_messages_around");
        let id = self.resolve(sid, exact)?;
        match op {
            "get_session_detail" => return self.detail(&id),
            "get_session_latest_descendant" => return self.latest(&id),
            "export_session_endpoint" => return self.export(&id),
            _ => {}
        }
        self.check_lineage(&id)?;
        let limit = args["limit"].as_u64().unwrap_or(500) as usize;
        let payload = match op {
            "get_session_messages" => self.page(&id, args)?,
            "get_session_message" => self.single(&id, args)?,
            "get_session_timeline" => timeline::get_session_timeline(
                self.db,
                &id,
                limit,
                args["after_row_id"].as_i64().unwrap_or_default(),
            )
            .available()?,
            "get_session_messages_around" => {
                let mut result = timeline::get_session_messages_around(
                    self.db,
                    &id,
                    args["row_id"].as_i64().ok_or(422u16)?,
                    limit,
                    args["tool_preview_chars"].as_u64().map(|n| n as usize),
                    &[],
                )
                .available()?
                .ok_or(404u16)?;
                let rows = project_page(result["messages"].as_array().ok_or(503u16)?, true);
                result["pagination"]["returned"] = rows.len().into();
                result["messages"] = rows.into();
                result
            }
            _ => return Err(404),
        };
        Ok(tagged(payload, &id, self.profile))
    }
}

impl Host for SessionHistory<'_> {
    fn authorize(&self, call: &Invocation<'_>) -> bool {
        let route = call.request.route;
        route.method == "GET"
            && matches!(
                route.operation,
                "get_sessions"
                    | "get_session_stats"
                    | "count_empty_sessions_endpoint"
                    | "get_session_detail"
                    | "get_session_latest_descendant"
                    | "get_session_mutation_snapshot"
                    | "get_session_messages"
                    | "get_session_timeline"
                    | "get_session_messages_around"
                    | "get_session_message"
                    | "export_session_endpoint"
                    | "search_sessions"
            )
            && call.principal.is_some_and(|p| {
                p.valid()
                    && matches!(p.source, Source::Session | Source::Native | Source::Bearer)
                    && p.profile.as_deref().is_none_or(|s| s == self.profile)
            })
    }
    fn invoke(&self, call: Invocation<'_>) -> Response {
        if !self.authorize(&call) {
            return Err(403);
        }
        let args = call.arguments()?;
        if serving_profile_name(args["profile"].as_str(), self.profile) != self.profile {
            return Err(403);
        }
        if !self.now.is_finite() {
            return Err(503);
        }
        let tx = self.db.unchecked_transaction().available()?;
        let op = call.request.route.operation;
        let result = if op == "search_sessions" {
            // Search runs over a profile store. Refuse a mixed-owner
            // database rather than return an unscoped result set.
            if tx.query_row("SELECT EXISTS(SELECT 1 FROM sessions WHERE profile_name IS NOT NULL AND profile_name!=?)",
                [self.profile],|r|r.get::<_,bool>(0)).available()?{return Err(403)}
            SessionSearch {
                db: &tx,
                profile: self.profile,
                now: self.now,
            }
            .invoke(call)?
        } else {
            History {
                db: &tx,
                profile: self.profile,
                now: self.now,
            }
            .read(op, &args)?
        };
        tx.commit().available()?;
        Ok(result)
    }
}
