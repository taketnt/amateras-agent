pub fn mutation_refusal_status(reason: &str) -> u16 {
    match reason {
        "permission_denied" | "profile_mismatch" => 403,
        "not_found" => 404,
        "invalid_params" => 400,
        "invalid_project" => 422,
        "runtime_draining" | "storage_unavailable" => 503,
        _ => 409,
    }
}

crate::hermes_cli::config::readers! {
    Cfg {
        auto_archive => false,
        auto_archive_days => 3,
        min_interval_hours => 24,
    }
}

crate::native::inputs::fields! {
    Params {
        expected_generation,
    }
}

pub const AUTO_ARCHIVE_CHECK_INTERVAL_S: f64 = 300.0;

crate::native::inputs::required! {
    Item {
        session,
    }
    Native {
        profile_id,
        subject,
    }
    Params {
        expected_generation,
        expected_revision,
        operation,
        payload,
        request_id,
        session_id,
    }
    Payload {
        sessions,
    }
    Row {
        is_active,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cfg {
        auto_archive => false,
        auto_archive_days => 3,
        min_interval_hours => 24,
    }
    Row {
        turn_started_at,
    }
    Session {
        last_active,
        profile_home,
        running,
    }
}

crate::native::inputs::assign! {
    Call {
        set_expected_generation ["expected_generation"],
    }
    Params {
        set_expected_generation ["expected_generation"],
    }
    Row {
        set_turn_started_at ["turn_started_at"] => null,
    }
}

crate::native::inputs::checks! {
    Params {
        expected_generation_is_not_null ["expected_generation"] ne => null,
    }
    Row {
        turn_started_at_is_not_null ["turn_started_at"] ne => null,
    }
}

use crate::persistence::sqlite::conversation::_store::{session_list, sql_common, timeline};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet};

pub(crate) type Response = Result<Value, u16>;
pub(crate) trait Storage<T> {
    fn available(self) -> Result<T, u16>;
}
impl<T> Storage<T> for rusqlite::Result<T> {
    fn available(self) -> Result<T, u16> {
        self.map_err(|_| 503)
    }
}

fn enabled(v: &Value) -> bool {
    v == true || v == 1
}
fn stamp(row: &mut Value, profile: &str, now: f64) {
    row["profile"] = profile.into();
    row["is_default_profile"] = (profile == "default").into();
    let active =
        row["ended_at"].is_null() && row["last_active"].as_f64().is_some_and(|t| now - t < 300.);
    row["is_active"] = active.into();
    if !active {
        row["turn_started_at"] = Value::Null
    }
    for key in ["pinned", "archived"] {
        row[key] = enabled(&row[key]).into()
    }
}
fn csv(args: &Value, key: &str) -> Vec<String> {
    args[key]
        .as_str()
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .collect()
}
struct Filter {
    sources: Vec<String>,
    exclude: Vec<String>,
    cwd: Option<String>,
    min: u64,
    archived: Option<bool>,
    recent: bool,
    limit: usize,
    offset: usize,
    full: bool,
}
impl Filter {
    fn new(args: &Value) -> Result<Self, u16> {
        let sources = if let Some(s) = args["source"].as_str().filter(|s| !s.is_empty()) {
            vec![s.to_string()]
        } else {
            csv(args, "sources")
        };
        Ok(Self {
            sources,
            exclude: csv(args, "exclude_sources"),
            cwd: args["cwd_prefix"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(|s| s.trim_end_matches('/').to_owned()),
            min: args["min_messages"].as_u64().unwrap_or_default(),
            archived: match args["archived"].as_str() {
                Some("exclude") => Some(false),
                Some("include") => None,
                Some("only") => Some(true),
                _ => return Err(400),
            },
            recent: match args["order"].as_str() {
                Some("recent") => true,
                Some("created") => false,
                _ => return Err(400),
            },
            limit: args["limit"].as_u64().unwrap_or(20) as usize,
            offset: args["offset"].as_u64().unwrap_or_default() as usize,
            full: args["full"] == true,
        })
    }
    fn accepts(&self, row: &Value, count: u64) -> bool {
        let source = row["source"].as_str().unwrap_or_default();
        let selected = self.sources.iter().any(|s| s == source);
        let cwd = row["cwd"].as_str().unwrap_or_default();
        (selected || self.sources.is_empty() && source != "subagent")
            && !self.exclude.iter().any(|s| s == source)
            && self.archived.is_none_or(|v| v == enabled(&row["archived"]))
            && count >= self.min
            && self.cwd.as_ref().is_none_or(|dir| {
                cwd == dir || cwd.strip_prefix(dir).is_some_and(|s| s.starts_with('/'))
            })
    }
}

pub(crate) struct History<'a> {
    pub db: &'a Connection,
    pub profile: &'a str,
    pub now: f64,
}
impl History<'_> {
    // Use the same profile boundary for direct IDs, prefix lookups and
    // every segment that may contribute messages to a transcript.
    pub fn owns(&self, id: &str) -> Result<bool, u16> {
        self.db
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sessions WHERE id=?1
            AND (profile_name IS NULL OR profile_name=?2) AND hidden=0 AND archived IN (0,1))",
                params![id, self.profile],
                |r| r.get(0),
            )
            .available()
    }
    pub fn resolve(&self, id: &str, exact: bool) -> Result<String, u16> {
        if id.trim().is_empty() {
            return Err(404);
        }
        if self.owns(id)? {
            return Ok(id.to_owned());
        }
        if exact {
            return Err(404);
        }
        let mut stmt = self
            .db
            .prepare(
                "SELECT id FROM sessions WHERE (profile_name IS NULL OR profile_name=?)
            AND hidden=0 AND archived IN (0,1) AND substr(id,1,length(?2))=?2 LIMIT 2",
            )
            .available()?;
        let mut rows = stmt.query(params![self.profile, id]).available()?;
        let found = rows.next().available()?.ok_or(404u16)?.get(0).available()?;
        if rows.next().available()?.is_some() {
            return Err(404);
        }
        Ok(found)
    }
    pub fn check_lineage(&self, id: &str) -> Result<(), u16> {
        for sid in sql_common::resume_lineage_ids(self.db, id).available()? {
            if !self.owns(&sid)? {
                return Err(404);
            }
        }
        Ok(())
    }
    pub fn snapshot(&self, id: &str) -> Response {
        let project = if self.column("project_id")? {
            "project_id"
        } else {
            "NULL"
        };
        let sql=format!("SELECT runtime_revision,runtime_generation,{project} FROM sessions
            WHERE id=? AND (profile_name IS NULL OR profile_name=?) AND hidden=0 AND archived IN (0,1)");
        let row=self.db.query_row(&sql,params![id,self.profile],|r|Ok(json!({
                "session_id":id,"exists":true,"runtime_revision":r.get::<_,i64>(0)?,
                "runtime_generation":r.get::<_,Option<i64>>(1)?,"project_id":r.get::<_,Option<String>>(2)?
            }))).optional().available()?;
        if let Some(row) = row {
            return Ok(row);
        }
        if self
            .db
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sessions WHERE id=?)",
                [id],
                |r| r.get::<_, bool>(0),
            )
            .available()?
        {
            return Err(404);
        }
        Ok(
            json!({"session_id":id,"exists":false,"runtime_revision":0,"runtime_generation":null,"project_id":null}),
        )
    }
    fn column(&self, key: &str) -> Result<bool, u16> {
        self.db
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM pragma_table_info('sessions') WHERE name=?)",
                [key],
                |r| r.get(0),
            )
            .available()
    }
    pub fn empty(&self) -> Response {
        let count:i64=self.db.query_row("SELECT count(*) FROM sessions s WHERE s.archived=0 AND s.hidden=0
            AND (s.profile_name IS NULL OR s.profile_name=?) AND s.row_count=0 AND s.ended_at IS NOT NULL
            AND coalesce(s.pinned,0)=0 AND NOT EXISTS(SELECT 1 FROM messages WHERE session_id=s.id)
            AND CASE WHEN json_valid(s.model_config) THEN json_extract(s.model_config,'$._voice_chat') IS NOT 1 ELSE 1 END",
            [self.profile],|r|r.get(0)).available()?;
        Ok(json!({"count":count}))
    }
    pub fn latest(&self, id: &str) -> Response {
        let sql = format!(
            "SELECT c.id FROM sessions c JOIN sessions p ON c.parent_session_id=p.id
            WHERE p.id=? AND (c.profile_name IS NULL OR c.profile_name=?) AND c.hidden=0
            AND c.archived IN (0,1) AND {} ORDER BY c.started_at DESC,c.id ASC",
            sql_common::CONTINUATION_EDGE
        );
        let mut stmt = self.db.prepare(&sql).available()?;
        let mut path = vec![id.to_owned()];
        let mut seen = HashSet::from([id.to_owned()]);
        while let Some(current) = path.last() {
            let mut children = stmt.query(params![current, self.profile]).available()?;
            let mut next = None;
            while let Some(row) = children.next().available()? {
                let child: String = row.get(0).available()?;
                if seen.insert(child.clone()) {
                    next = Some(child);
                    break;
                }
            }
            let Some(child) = next else { break };
            path.push(child)
        }
        Ok(
            json!({"requested_session_id":id,"session_id":path.last(),"changed":path.len()>1,"path":path}),
        )
    }

    // Select compact, public metadata only. Resolve large fields for the
    // requested page after sorting and filtering, never for the whole store.
    pub(crate) fn metadata(&self, id: Option<&str>) -> Result<Vec<Value>, u16> {
        let mut fields = String::new();
        let mut stmt = self
            .db
            .prepare("SELECT name FROM pragma_table_info('sessions')")
            .available()?;
        let names = stmt
            .query_map([], |r| r.get::<_, String>(0))
            .available()?
            .collect::<rusqlite::Result<HashSet<_>>>()
            .available()?;
        for key in [
            "project_id",
            "input_tokens",
            "output_tokens",
            "tool_call_count",
            "api_call_count",
            "estimated_cost_usd",
            "actual_cost_usd",
            "cache_read_tokens",
            "cache_write_tokens",
            "reasoning_tokens",
            "revision",
            "last_read_at",
            "workspace_key",
            "git_branch",
            "git_repo_root",
            "turn_started_at",
        ] {
            if names.contains(key) {
                fields.push_str(&format!(",'{key}',c.{key}"))
            }
        }
        let sql=format!("SELECT json_object('id',c.id,'parent_session_id',c.parent_session_id,'title',c.title,
            'source',c.source,'model',c.model,'started_at',c.started_at,'ended_at',c.ended_at,'end_reason',c.end_reason,
            'last_active',{},'cwd',c.cwd,'message_count',c.row_count,'archived',c.archived,'pinned',c.pinned,
            'runtime_revision',c.runtime_revision,'runtime_generation',c.runtime_generation{fields}),
            CASE WHEN p.id IS NOT NULL AND {} THEN 1 ELSE 0 END
            FROM sessions c LEFT JOIN sessions p ON c.parent_session_id=p.id AND p.hidden=0 AND p.archived IN (0,1)
            AND (p.profile_name IS NULL OR p.profile_name=?1)
            WHERE c.hidden=0 AND c.archived IN (0,1) AND (c.profile_name IS NULL OR c.profile_name=?1)
            AND (?2 IS NULL OR c.id=?2)",sql_common::sql_session_last_active("c"),sql_common::CONTINUATION_EDGE);
        let mut query = self.db.prepare(&sql).available()?;
        let mut rows = query.query(params![self.profile, id]).available()?;
        let mut out = Vec::new();
        while let Some(row) = rows.next().available()? {
            let raw: String = row.get(0).available()?;
            let mut doc: Value = serde_json::from_str(&raw).map_err(|_| 503u16)?;
            if row.get::<_, bool>(1).available()? {
                doc["continuation_kind"] = "compression".into()
            }
            for k in [
                "input_tokens",
                "output_tokens",
                "tool_call_count",
                "api_call_count",
            ] {
                if doc[k].is_null() {
                    doc[k] = 0.into()
                }
            }
            out.push(doc)
        }
        Ok(out)
    }
    pub(crate) fn decorate(&self, row: &mut Value, full: bool) -> Result<(), u16> {
        let sid = row["id"].as_str().ok_or(503u16)?.to_owned();
        let mut stmt = self
            .db
            .prepare_cached("SELECT body FROM messages WHERE session_id=? ORDER BY rowid LIMIT 400")
            .available()?;
        let mut rows = stmt.query([&sid]).available()?;
        let mut preview = None;
        while let Some(raw) = rows.next().available()? {
            let msg: Value =
                serde_json::from_str(&raw.get::<_, String>(0).available()?).map_err(|_| 503u16)?;
            if let Some(text) = timeline::prompt_text(&msg) {
                preview = Some(timeline::preview(&text));
                break;
            }
        }
        row["preview"] = json!(preview);
        if full {
            let (prompt,config):(Option<String>,Option<String>)=self.db.query_row("SELECT coalesce(p.prompt,s.system_prompt),s.model_config
                FROM sessions s LEFT JOIN system_prompts p ON p.hash=s.system_prompt_hash WHERE s.id=?",
                [&sid],|r|Ok((r.get(0)?,r.get(1)?))).available()?;
            row["system_prompt"] = json!(prompt);
            row["model_config"] = config
                .and_then(|v| serde_json::from_str(&v).ok())
                .unwrap_or(Value::Null);
        }
        stamp(row, self.profile, self.now);
        Ok(())
    }
    pub fn detail(&self, id: &str) -> Response {
        let mut row = self.metadata(Some(id))?.pop().ok_or(404u16)?;
        self.decorate(&mut row, false)?;
        Ok(row)
    }
    pub fn stats(&self) -> Response {
        let sql=format!("SELECT c.source,c.archived,count(*) FROM sessions c
            WHERE (c.profile_name IS NULL OR c.profile_name=?1) AND c.hidden=0 AND c.archived IN (0,1)
            AND NOT EXISTS(SELECT 1 FROM sessions p WHERE p.id=c.parent_session_id AND p.hidden=0 AND p.archived IN(0,1)
                AND (p.profile_name IS NULL OR p.profile_name=?1) AND {})
            GROUP BY c.source,c.archived",sql_common::CONTINUATION_EDGE);
        let mut stmt = self.db.prepare(&sql).available()?;
        let mut rows = stmt.query([self.profile]).available()?;
        let mut by_source = BTreeMap::new();
        let (mut total, mut archived) = (0i64, 0i64);
        while let Some(r) = rows.next().available()? {
            let name = r
                .get::<_, Option<String>>(0)
                .available()?
                .unwrap_or_default();
            let n = r.get::<_, i64>(2).available()?;
            *by_source.entry(name).or_insert(0i64) += n;
            total += n;
            if r.get::<_, bool>(1).available()? {
                archived += n
            }
        }
        let messages:i64=self.db.query_row("SELECT count(*) FROM messages m JOIN sessions s ON s.id=m.session_id
            WHERE s.archived IN (0,1) AND s.hidden=0 AND (s.profile_name IS NULL OR s.profile_name=?)",
            [self.profile],|r|r.get(0)).available()?;
        Ok(
            json!({"total":total,"active_store":total-archived,"archived":archived,"messages":messages,"by_source":by_source}),
        )
    }

    pub(crate) fn collection_rows(&self, args: &Value) -> Result<Vec<Value>, u16> {
        let mut rows = self.projected(&Filter::new(args)?)?;
        for row in &mut rows {
            stamp(row, self.profile, self.now)
        }
        Ok(rows)
    }
    fn projected(&self, filter: &Filter) -> Result<Vec<Value>, u16> {
        let metadata = self.metadata(None)?;
        let mut tips = HashMap::new();
        let mut titles = HashMap::new();
        let mut children: HashMap<String, String> = HashMap::new();
        let mut roots = vec![];
        for row in metadata {
            let id = row["id"].as_str().ok_or(503u16)?.to_owned();
            if let Some(title) = row["title"].as_str() {
                titles.insert(id.clone(), title.to_string());
            }
            if row["continuation_kind"] == "compression" {
                let parent = row["parent_session_id"].as_str().ok_or(503u16)?;
                let slot = children
                    .entry(parent.to_string())
                    .or_insert_with(|| id.clone());
                if let Some(existing) = tips.get(slot) {
                    let old: &Value = existing;
                    if row["started_at"].as_f64() > old["started_at"].as_f64()
                        || (row["started_at"] == old["started_at"] && id < *slot)
                    {
                        slot.clone_from(&id)
                    }
                }
                tips.insert(id, row);
            } else {
                roots.push(row)
            }
        }
        let mut chains = HashMap::new();
        for root in &roots {
            let id = root["id"].as_str().ok_or(503u16)?;
            let mut chain = vec![id.to_owned()];
            while let Some(child) = chain.last().and_then(|key| children.get(key)) {
                // One parent per child. Reachable chains cannot enter a
                // cycle, but still bound traversal for malformed stores.
                if chain.len() > children.len() {
                    break;
                }
                chain.push(child.clone())
            }
            if chain.len() > 1 {
                chains.insert(id.to_owned(), chain);
            }
        }
        let mut rows = Vec::new();
        for mut root in roots {
            let id = root["id"].as_str().ok_or(503u16)?.to_owned();
            let mut count = root["message_count"].as_u64().unwrap_or_default();
            let mut activity = root["last_active"].as_f64().unwrap_or_default();
            if let Some(chain) = chains.get(&id) {
                for segment in chain.iter().skip(1).filter_map(|k| tips.get(k)) {
                    count =
                        count.saturating_add(segment["message_count"].as_u64().unwrap_or_default());
                    activity = activity.max(segment["last_active"].as_f64().unwrap_or_default());
                }
            }
            session_list::project_compression_tips(
                std::slice::from_mut(&mut root),
                &chains,
                &tips,
                &titles,
            );
            root["last_active"] = activity.into();
            if filter.accepts(&root, count) {
                rows.push(root)
            }
        }
        let key = if filter.recent {
            "last_active"
        } else {
            "started_at"
        };
        rows.sort_by(|a, b| {
            enabled(&b["pinned"])
                .cmp(&enabled(&a["pinned"]))
                .then_with(|| {
                    b[key]
                        .as_f64()
                        .unwrap_or_default()
                        .total_cmp(&a[key].as_f64().unwrap_or_default())
                })
                .then_with(|| a["id"].as_str().cmp(&b["id"].as_str()))
        });
        Ok(rows)
    }
    pub fn list(&self, args: &Value) -> Response {
        let filter = Filter::new(args)?;
        let mut rows = self.projected(&filter)?;
        let total = rows.len();
        let pinned = rows.partition_point(|r| enabled(&r["pinned"]));
        let mut selected = rows.drain(..pinned).collect::<Vec<_>>();
        selected.extend(rows.into_iter().skip(filter.offset).take(filter.limit));
        for row in &mut selected {
            self.decorate(row, filter.full)?
        }
        Ok(
            json!({"sessions":selected,"total":total,"limit":filter.limit,"offset":filter.offset,"storage":{}}),
        )
    }
}
