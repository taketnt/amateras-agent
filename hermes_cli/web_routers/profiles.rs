use crate::hermes_cli::web_server::{Kind, Param, Route};
pub const SESSIONS_ROUTER: &[Route] = &[
    Route::new("GET", "/api/profiles/sessions", "get_profiles_sessions")
        .router("profiles")
        .params(&[
            Param::new("limit", Kind::Int, false)
                .fallback("20")
                .range(0, 500),
            Param::new("offset", Kind::Int, false)
                .fallback("0")
                .range(0, i64::MAX),
            Param::new("min_messages", Kind::Int, false).fallback("0"),
            Param::new("archived", Kind::Str, false).fallback("exclude"),
            Param::new("order", Kind::Str, false).fallback("recent"),
            Param::new("profile", Kind::Str, false),
            Param::new("source", Kind::Str, false),
            Param::new("sources", Kind::Str, false),
            Param::new("exclude_sources", Kind::Str, false),
            Param::new("full", Kind::Bool, false).fallback("false"),
            Param::new("search", Kind::Str, false),
            Param::new("active_before", Kind::Float, false),
            Param::new("max_messages", Kind::Int, false).range(0, i64::MAX),
            Param::new("exclude_pinned", Kind::Bool, false).fallback("false"),
        ]),
    Route::new(
        "GET",
        "/api/profiles/sessions/sidebar",
        "get_profiles_sessions_sidebar",
    )
    .router("profiles")
    .params(&[
        Param::new("recents_profile", Kind::Str, false),
        Param::new("recents_limit", Kind::Int, false).fallback("20"),
        Param::new("recents_exclude", Kind::Str, false),
        Param::new("cron_limit", Kind::Int, false).fallback("50"),
        Param::new("messaging_limit", Kind::Int, false).fallback("100"),
        Param::new("messaging_exclude", Kind::Str, false),
    ]),
    Route::new(
        "GET",
        "/api/profiles/projects/tree",
        "get_profiles_projects_tree",
    )
    .router("profiles")
    .params(&[
        Param::new("preview_limit", Kind::Int, false).fallback("3"),
        Param::new("session_limit", Kind::Int, false).fallback("2000"),
        Param::new("profile", Kind::Str, false),
    ]),
    Route::new(
        "POST",
        "/api/profiles/sessions/pull-requests",
        "post_profiles_sessions_pull_requests",
    )
    .router("profiles")
    .body("SessionPrScanBody", true)
    .params(&[Param::new("profile", Kind::Str, false)]),
];
pub const ROUTER: &[Route] = &[
    Route::new("GET", "/api/profiles", "list_profiles_endpoint").router("profiles"),
    Route::new("POST", "/api/profiles", "create_profile_endpoint")
        .router("profiles")
        .body("ProfileCreate", true),
    Route::new("GET", "/api/profiles/active", "get_active_profile_endpoint").router("profiles"),
    Route::new(
        "POST",
        "/api/profiles/active",
        "set_active_profile_endpoint",
    )
    .router("profiles")
    .body("ProfileActiveUpdate", true),
    Route::new(
        "GET",
        "/api/profiles/{name}/setup-command",
        "get_profile_setup_command",
    )
    .router("profiles")
    .params(&[Param::new("name", Kind::Str, true)]),
    Route::new(
        "POST",
        "/api/profiles/{name}/open-terminal",
        "open_profile_terminal_endpoint",
    )
    .router("profiles")
    .params(&[Param::new("name", Kind::Str, true)]),
    Route::new("PATCH", "/api/profiles/{name}", "rename_profile_endpoint")
        .router("profiles")
        .body("ProfileRename", true)
        .params(&[Param::new("name", Kind::Str, true)]),
    Route::new("DELETE", "/api/profiles/{name}", "delete_profile_endpoint")
        .router("profiles")
        .params(&[Param::new("name", Kind::Str, true)]),
    Route::new("GET", "/api/profiles/{name}/soul", "get_profile_soul")
        .router("profiles")
        .params(&[Param::new("name", Kind::Str, true)]),
    Route::new("PUT", "/api/profiles/{name}/soul", "update_profile_soul")
        .router("profiles")
        .body("ProfileSoulUpdate", true)
        .params(&[Param::new("name", Kind::Str, true)]),
    Route::new(
        "PUT",
        "/api/profiles/{name}/description",
        "update_profile_description_endpoint",
    )
    .router("profiles")
    .body("ProfileDescriptionUpdate", true)
    .params(&[Param::new("name", Kind::Str, true)]),
    Route::new(
        "PUT",
        "/api/profiles/{name}/model",
        "update_profile_model_endpoint",
    )
    .router("profiles")
    .body("ProfileModelUpdate", true)
    .params(&[Param::new("name", Kind::Str, true)]),
    Route::new(
        "POST",
        "/api/profiles/{name}/describe-auto",
        "describe_profile_auto_endpoint",
    )
    .router("profiles")
    .body("ProfileDescribeAuto", true)
    .params(&[Param::new("name", Kind::Str, true)]),
    Route::new(
        "POST",
        "/api/profiles/{name}/export",
        "export_profile_endpoint",
    )
    .router("profiles")
    .body("ProfileExport", true)
    .params(&[Param::new("name", Kind::Str, true)]),
    Route::new(
        "POST",
        "/api/profiles/{name}/export/download",
        "download_profile_export_endpoint",
    )
    .router("profiles")
    .body("ProfileExport", false)
    .params(&[Param::new("name", Kind::Str, true)]),
    Route::new("POST", "/api/profiles/import", "import_profile_endpoint")
        .router("profiles")
        .body("ProfileImport", true),
    Route::new(
        "GET",
        "/api/profiles/{name}/desktop-overlay",
        "get_profile_desktop_overlay",
    )
    .router("profiles")
    .params(&[Param::new("name", Kind::Str, true)]),
];

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    pub struct ListRowFilter {
        archived: String,
        search: String => "",
        active_before: Option<f64> => null,
        max_messages: Option<i64> => null,
        exclude_pinned: bool => false,
        owner: serde_json::Value => null,
    }
}

crate::native::patterns::compiled!(
    PR_URL_PATTERN,
    r#"^https://github\.com/[\w.-]+/[\w.-]+/pull/(\d+)/?$"#
);

crate::native::inputs::fields! {
    Arguments {
        exclude_pinned,
        profile,
        recents_profile,
    }
}

pub const SIDEBAR_CACHE_TTL_SECONDS: f64 = 5.0;
pub const SIDEBAR_CACHE_MAX_ENTRIES: usize = 32;
pub const SIDEBAR_PROFILE_CACHE_MAX_ENTRIES: usize = 512;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Existing {
        is_auto ["isAuto"],
        last_active ["lastActive"] || 0,
        preview_sessions ["previewSessions"] || [],
        repos || [],
        session_count ["sessionCount"] || 0,
    }
}

crate::native::inputs::required! {
    Cap {
        cron,
        messaging,
        recents,
    }
    Entry {
        id,
    }
    Err {
        profile,
    }
    Existing {
        sessions,
    }
    Project {
        id,
    }
    Row {
        id,
    }
    Slices {
        recents,
        usage,
    }
    Tree {
        projects,
        scoped_session_ids,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Existing {
        session_count ["sessionCount"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Row {
        last_active_or_started_at ["last_active", "started_at"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Entry {
        session_count ["sessionCount"] || 0,
        sessions || [],
    }
    Err {
        error => "",
        profile,
    }
    Lane {
        sessions || [],
    }
    Project {
        is_auto ["isAuto"],
        last_active ["lastActive"] || 0,
        path,
        preview_sessions ["previewSessions"] || [],
        repos || [],
    }
    Result {
        errors,
    }
    Row {
        archived,
        bot_title || "",
        display_name || "",
        id || "",
        last_active,
        message_count || 0,
        name,
        pinned,
        preview || "",
        started_at || 0,
        title || "",
    }
}

crate::native::inputs::assign! {
    Body {
        set_profiles_failed ["profiles_failed"],
    }
    Existing {
        set_last_active ["lastActive"],
        set_preview_sessions ["previewSessions"],
        set_repos ["repos"],
        set_session_count ["sessionCount"],
    }
    Project {
        set_merge_key ["mergeKey"],
    }
    Row {
        set_display_name ["display_name"],
        set_display_name_from_machine ["display_name_from_machine"] => true,
    }
    Session {
        set_is_default_profile ["is_default_profile"],
        set_profile ["profile"],
    }
}

crate::native::inputs::checks! {
    Existing {
        has_is_auto ["isAuto"] truthy,
    }
    Project {
        has_is_auto ["isAuto"] truthy,
    }
    Row {
        has_pinned ["pinned"] truthy,
        name_is_default ["name"] eq => "default",
    }
}

crate::native::inputs::normalized! {
    Row {
        bot_title_strip ["bot_title"] trim false true => "",
        display_name_strip ["display_name"] trim false true => "",
    }
}

use crate::hermes_cli::{
    dashboard_auth::base::Source,
    web_deps::{Host, Invocation},
    web_server_sessions::{History, Response, Storage},
};
use rusqlite::Connection;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet};

/// Profile selection is limited to stores already opened by the host.
/// A missing database, known corruption and a transient failure have
/// different effects on the sidebar's retry UI.
#[derive(Clone, Copy)]
pub enum ProfileStore<'a> {
    Open(&'a Connection),
    Empty,
    Corrupt,
    Unavailable,
}
pub struct ProfileSessions<'a> {
    pub profiles: BTreeMap<String, ProfileStore<'a>>,
    pub now: f64,
}
fn selector(op: &str) -> Option<&'static str> {
    match op {
        "get_profiles_sessions" => Some("profile"),
        "get_profiles_sessions_sidebar" => Some("recents_profile"),
        _ => None,
    }
}
fn folded(text: &str) -> String {
    text.to_lowercase()
        .replace('\u{307}', "")
        .replace('ı', "i")
        .replace('ß', "ss")
        .replace('ς', "σ")
}
fn recent(row: &Value, key: &str) -> f64 {
    row[key]
        .as_f64()
        .or_else(|| row["started_at"].as_f64())
        .unwrap_or_default()
}
fn sort(rows: &mut [Value], key: &str) {
    rows.sort_by(|a, b| recent(b, key).total_cmp(&recent(a, key)))
}
fn window(rows: Vec<Value>, offset: usize, limit: usize) -> Vec<Value> {
    rows.into_iter()
        .skip(offset)
        .enumerate()
        .filter_map(|(i, row)| (i < limit || row["pinned"] == true).then_some(row))
        .collect()
}
fn excluded(args: &Value, key: &str, row: &Value) -> bool {
    args[key]
        .as_str()
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .any(|s| !s.is_empty() && row["source"] == s)
}
fn cap(args: &Value, key: &str, default: i64) -> usize {
    args[key].as_i64().unwrap_or(default).clamp(1, 500) as usize
}

#[derive(Default)]
struct Report {
    errors: Vec<Value>,
    storage: BTreeMap<String, &'static str>,
    failed: BTreeMap<String, Value>,
    totals: BTreeMap<String, usize>,
    usage: BTreeMap<String, Value>,
    truncated: BTreeMap<String, bool>,
    sessions: Vec<Value>,
    pins: Vec<Value>,
    cron: Vec<Value>,
    messaging: Vec<Value>,
    successes: usize,
}
impl Report {
    fn fail(&mut self, name: &str) {
        let error = "session store unavailable";
        self.errors.push(json!({"profile":name,"error":error}));
        self.failed.insert(
            name.into(),
            json!({"failed":true,"retry":true,"error":error}),
        );
    }
    fn append(&mut self, name: &str, mut page: ProfilePage, args: &Value, sidebar: bool) {
        self.successes += 1;
        if !sidebar {
            self.totals.insert(name.to_string(), page.total);
            self.sessions.append(&mut page.sessions);
            self.pins.append(&mut page.pins);
            return;
        }
        let mut cron = vec![];
        let mut messaging = vec![];
        let mut recents = vec![];
        for row in page.sessions {
            if row["source"] == "cron" {
                cron.push(row.clone())
            }
            if !excluded(args, "messaging_exclude", &row) {
                messaging.push(row.clone())
            }
            if !excluded(args, "recents_exclude", &row) {
                recents.push(row)
            }
        }
        let size = cap(args, "recents_limit", 20);
        self.truncated.insert(name.into(), recents.len() >= size);
        self.usage.insert(
            name.into(),
            json!({"sessions":recents.len(),"tokens":page.tokens,"cost_usd":page.cost}),
        );
        self.sessions.extend(window(recents, 0, size));
        self.cron
            .extend(window(cron, 0, cap(args, "cron_limit", 50)));
        self.messaging
            .extend(window(messaging, 0, cap(args, "messaging_limit", 100)));
    }
    fn list(mut self, args: &Value, search: &str) -> Value {
        let key = if args["order"] == "created" {
            "started_at"
        } else {
            "last_active"
        };
        let offset = args["offset"].as_u64().unwrap_or_default() as usize;
        let limit = args["limit"].as_u64().unwrap_or(20) as usize;
        sort(&mut self.sessions, key);
        let mut rows = window(self.sessions, offset, limit);
        sort(&mut self.pins, key);
        rows.extend(self.pins);
        let mut result = json!({"sessions":rows,"total":self.totals.values().sum::<usize>(),
            "profile_totals":self.totals,"errors":self.errors,"storage":self.storage,"limit":limit,"offset":offset});
        if !search.is_empty() {
            result["search"] = search.into()
        }
        result
    }
    fn sidebar(self, args: &Value) -> Value {
        let mut result = json!({"errors":self.errors,"storage":self.storage});
        let failed = self.successes == 0 && !self.failed.is_empty();
        if !failed && !self.failed.is_empty() {
            result["profiles_failed"] = json!(self.failed)
        }
        for (key, mut rows, limit) in [
            ("recents", self.sessions, cap(args, "recents_limit", 20)),
            ("cron", self.cron, cap(args, "cron_limit", 50)),
            (
                "messaging",
                self.messaging,
                cap(args, "messaging_limit", 100),
            ),
        ] {
            let total = rows.len();
            let mut part = if failed {
                json!({"failed":true,"retry":true,"errors":self.errors})
            } else {
                sort(&mut rows, "last_active");
                json!({"sessions":window(rows,0,limit)})
            };
            if key == "recents" {
                part["profiles_usage"] = json!(self.usage);
                part["profiles_truncated"] = json!(self.truncated);
            }
            if key == "messaging" {
                part["total"] = total.into()
            }
            if !failed && !self.failed.is_empty() {
                part["profiles_failed"] = json!(self.failed);
                part["errors"] = json!(self.errors);
            }
            result[key] = part;
        }
        result
    }
}

#[derive(Default)]
struct ProfilePage {
    sessions: Vec<Value>,
    pins: Vec<Value>,
    tokens: u64,
    cost: f64,
    total: usize,
}

// A cleanup candidate must not be returned if its family could include a
// pinned record. This is a read-only filter and never authorizes deletion.
fn pinned_families(db: &Connection) -> Result<HashSet<String>, u16> {
    let mut links: HashMap<String, Vec<String>> = HashMap::new();
    let mut stack = vec![];
    let mut stmt = db
        .prepare(
            "SELECT id,parent_session_id,pinned,CASE WHEN json_valid(model_config)
        THEN json_extract(model_config,'$._delegate_from') END FROM sessions",
        )
        .available()?;
    let mut rows = stmt.query([]).available()?;
    while let Some(row) = rows.next().available()? {
        let id: String = row.get(0).available()?;
        if row
            .get::<_, Option<bool>>(2)
            .available()?
            .unwrap_or_default()
        {
            stack.push(id.clone())
        }
        for index in [1, 3] {
            if let Some(parent) = row
                .get::<_, Option<String>>(index)
                .available()?
                .filter(|s| !s.is_empty())
            {
                links.entry(parent.clone()).or_default().push(id.clone());
                links.entry(id.clone()).or_default().push(parent);
            }
        }
    }
    let mut seen = HashSet::new();
    while let Some(id) = stack.pop() {
        if seen.insert(id.clone()) {
            stack.extend(links.remove(&id).unwrap_or_default())
        }
    }
    Ok(seen)
}

fn usage(db: &Connection, name: &str) -> Result<(u64, f64), u16> {
    let mut stmt = db
        .prepare("SELECT name FROM pragma_table_info('sessions')")
        .available()?;
    let names = stmt
        .query_map([], |r| r.get::<_, String>(0))
        .available()?
        .collect::<rusqlite::Result<HashSet<_>>>()
        .available()?;
    let column = |k: &str| {
        if names.contains(k) {
            format!("coalesce({k},0)")
        } else {
            "0".into()
        }
    };
    let cost = if names.contains("actual_cost_usd") {
        format!("coalesce(actual_cost_usd,{})", column("estimated_cost_usd"))
    } else {
        column("estimated_cost_usd")
    };
    let sql = format!(
        "SELECT coalesce(sum({}+{}),0),coalesce(sum({cost}),0) FROM sessions WHERE
        (profile_name IS NULL OR profile_name=?1) AND hidden=0 AND archived IN (0,1)",
        column("input_tokens"),
        column("output_tokens")
    );
    db.query_row(&sql, [name], |r| Ok((r.get(0)?, r.get(1)?)))
        .available()
}

impl ProfileSessions<'_> {
    fn page(
        &self,
        db: &Connection,
        name: &str,
        args: &Value,
        sidebar: bool,
        search: &str,
    ) -> Result<ProfilePage, u16> {
        let tx = db.unchecked_transaction().available()?;
        let history = History {
            db: &tx,
            profile: name,
            now: self.now,
        };
        let mut query = if sidebar {
            json!({"order":"recent","min_messages":1,"archived":"exclude"})
        } else {
            args.clone()
        };
        let before = args["active_before"].as_f64();
        let max = args["max_messages"].as_u64();
        let omit = args["exclude_pinned"] == true;
        let backfill = query["archived"] == "only"
            && search.is_empty()
            && before.is_none()
            && max.is_none()
            && !omit;
        if backfill {
            query["archived"] = "include".into()
        }
        let pinned = if omit {
            pinned_families(&tx)?
        } else {
            HashSet::new()
        };
        let mut page = ProfilePage::default();
        if sidebar {
            (page.tokens, page.cost) = usage(&tx, name)?
        }
        let key = if query["order"] == "created" {
            "started_at"
        } else {
            "last_active"
        };
        for mut row in history.collection_rows(&query)? {
            if backfill && row["archived"] != true {
                if row["pinned"] == true {
                    history.decorate(&mut row, args["full"] == true)?;
                    page.pins.push(row)
                }
                continue;
            }
            if !search.is_empty() {
                history.decorate(&mut row, false)?
            }
            if !search.is_empty()
                && !["id", "preview", "title"]
                    .iter()
                    .any(|k| row[*k].as_str().is_some_and(|s| folded(s).contains(search)))
            {
                continue;
            }
            if before.is_some_and(|t| {
                let a = recent(&row, "last_active");
                a <= 0. || a >= t
            }) || max.is_some_and(|m| row["message_count"].as_u64().unwrap_or_default() > m)
                || row["id"].as_str().is_some_and(|id| pinned.contains(id))
            {
                continue;
            }
            page.sessions.push(row)
        }
        sort(&mut page.sessions, key);
        page.total = page.sessions.len();
        // A global window never needs a non-pinned row past the same
        // prefix of a profile. Fetch prompts only for candidates.
        if !sidebar {
            let limit = args["limit"].as_u64().unwrap_or(20) as usize;
            let offset = args["offset"].as_u64().unwrap_or_default() as usize;
            page.sessions = window(page.sessions, 0, offset.saturating_add(limit));
        }
        let mut counts = [0usize; 3];
        for row in &mut page.sessions {
            if sidebar {
                let mut show = row["pinned"] == true;
                for (i, (selected, limit)) in [
                    (
                        !excluded(args, "recents_exclude", row),
                        cap(args, "recents_limit", 20),
                    ),
                    (row["source"] == "cron", cap(args, "cron_limit", 50)),
                    (
                        !excluded(args, "messaging_exclude", row),
                        cap(args, "messaging_limit", 100),
                    ),
                ]
                .into_iter()
                .enumerate()
                {
                    if selected {
                        show |= counts[i] < limit;
                        counts[i] += 1
                    }
                }
                if !show {
                    continue;
                }
            }
            if search.is_empty() || args["full"] == true {
                history.decorate(row, args["full"] == true)?
            }
        }
        tx.commit().available()?;
        Ok(page)
    }
}
impl Host for ProfileSessions<'_> {
    fn authorize(&self, call: &Invocation<'_>) -> bool {
        let Some(key) = selector(call.request.route.operation) else {
            return false;
        };
        call.request.route.method == "GET"
            && call.principal.is_some_and(|p| {
                p.valid()
                    && matches!(p.source, Source::Session | Source::Bearer | Source::Native)
                    && p.profile.as_deref().is_none_or(|own| {
                        own != "all" && call.request.query.get(key).is_some_and(|s| s == own)
                    })
            })
    }
    fn invoke(&self, call: Invocation<'_>) -> Response {
        if !self.authorize(&call) {
            return Err(403);
        }
        if !self.now.is_finite() {
            return Err(503);
        }
        let key = selector(call.request.route.operation).ok_or(403u16)?;
        let sidebar = key == "recents_profile";
        let args = call.arguments()?;
        if !sidebar
            && (!matches!(args["order"].as_str(), Some("recent" | "created"))
                || !matches!(
                    args["archived"].as_str(),
                    Some("include" | "exclude" | "only")
                ))
        {
            return Err(400);
        }
        let target = args[key]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("all");
        let search = folded(args["search"].as_str().unwrap_or_default().trim());
        let mut report = Report::default();
        for (name, store) in &self.profiles {
            if target != "all" && target != name {
                continue;
            }
            match store {
                ProfileStore::Empty => report.append(name, ProfilePage::default(), &args, sidebar),
                ProfileStore::Unavailable => report.fail(name),
                ProfileStore::Corrupt => {
                    report.storage.insert(name.clone(), "corrupt");
                }
                ProfileStore::Open(db) => match self.page(db, name, &args, sidebar, &search) {
                    Ok(page) => report.append(name, page, &args, sidebar),
                    Err(_) => report.fail(name),
                },
            }
        }
        Ok(if sidebar {
            report.sidebar(&args)
        } else {
            report.list(&args, &search)
        })
    }
}

use crate::{
    hermes_cli::projects_db, persistence::sqlite::conversation::_store::messages::visit_pr_outputs,
    tui_gateway::project_tree,
};

/// The caller grants a map of stores. Only the matching project's
/// project_agents rows are visible, even when projects.db is shared.
pub struct ProfileProjects<'a> {
    pub sessions: ProfileSessions<'a>,
    pub projects: Option<&'a Connection>,
}

fn array_at(row: &mut Value, key: &str) -> Vec<Value> {
    match row[key].take() {
        Value::Array(values) => values,
        _ => vec![],
    }
}
fn count_field(row: &Value, key: &str) -> u64 {
    row[key].as_u64().unwrap_or_default()
}
fn add_count(row: &mut Value, other: &Value, key: &str) {
    row[key] = count_field(row, key)
        .saturating_add(count_field(other, key))
        .into()
}

fn merge_children(existing: &mut Value, other: &mut Value, key: &str) {
    let mut children = array_at(existing, key);
    let mut positions: HashMap<_, _> = children
        .iter()
        .enumerate()
        .filter_map(|(i, r)| Some((r["id"].as_str()?.to_owned(), i)))
        .collect();
    for mut item in array_at(other, key) {
        let Some(name) = item["id"].as_str() else {
            continue;
        };
        if let Some(&i) = positions.get(name) {
            let child = &mut children[i];
            add_count(child, &item, "sessionCount");
            if key == "repos" {
                merge_children(child, &mut item, "groups")
            } else {
                let mut sessions = array_at(child, "sessions");
                sessions.extend(array_at(&mut item, "sessions"));
                child["sessions"] = sessions.into();
            }
        } else {
            positions.insert(name.to_owned(), children.len());
            children.push(item)
        }
    }
    existing[key] = children.into()
}
fn merge_project(target: &mut Value, mut other: Value, limit: usize) {
    // User-chosen names, icons and colors take precedence over a label
    // inferred from the checkout's basename.
    if target["isAuto"] == true && other["isAuto"] != true {
        std::mem::swap(target, &mut other)
    }
    merge_children(target, &mut other, "repos");
    for key in ["totalTokens", "sessionCount"] {
        add_count(target, &other, key)
    }
    target["totalCostUsd"] =
        (recent(target, "totalCostUsd") + recent(&other, "totalCostUsd")).into();
    target["lastActive"] = recent(target, "lastActive")
        .max(recent(&other, "lastActive"))
        .into();
    let mut previews = array_at(target, "previewSessions");
    previews.extend(array_at(&mut other, "previewSessions"));
    sort(&mut previews, "last_active");
    previews.truncate(limit);
    target["previewSessions"] = previews.into();
}
#[derive(Default)]
struct ProjectIndex {
    projects: Vec<Value>,
    by_folder: HashMap<String, usize>,
    scoped: Vec<Value>,
    errors: Vec<Value>,
}
impl ProjectIndex {
    fn include(&mut self, mut tree: Value, limit: usize) {
        self.scoped
            .extend(array_at(&mut tree, "scoped_session_ids"));
        for mut project in array_at(&mut tree, "projects") {
            let Some(path) = project["path"]
                .as_str()
                .filter(|s| !s.is_empty())
                .or_else(|| project["id"].as_str())
            else {
                continue;
            };
            let key = project_tree::path_key(path);
            project["mergeKey"] = key.clone().into();
            if let Some(&index) = self.by_folder.get(&key) {
                merge_project(&mut self.projects[index], project, limit)
            } else {
                self.by_folder.insert(key, self.projects.len());
                self.projects.push(project)
            }
        }
    }
    fn finish(mut self) -> Value {
        sort(&mut self.projects, "lastActive");
        json!({"projects":self.projects,"active_id":null,"scoped_session_ids":self.scoped,"errors":self.errors})
    }
}

fn announcement(content: &str) -> Option<Value> {
    let envelope: Value = serde_json::from_str(content).ok()?;
    let url = envelope["output"].as_str()?.trim();
    let number: u64 = PR_URL_PATTERN
        .captures(url)?
        .get(1)?
        .as_str()
        .parse()
        .ok()?;
    Some(json!({"url":url,"number":number}))
}
fn requested_ids(body: &Value) -> Result<Vec<String>, u16> {
    crate::hermes_cli::web_models::validate("SessionPrScanBody", body).map_err(|_| 422u16)?;
    let mut seen = HashSet::new();
    Ok(body["ids"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|s| !s.is_empty() && seen.insert(*s))
        .take(2000)
        .map(str::to_owned)
        .collect())
}

impl ProfileProjects<'_> {
    fn one_tree(
        &self,
        profile: &str,
        store: ProfileStore<'_>,
        limit: usize,
        session_limit: usize,
    ) -> Response {
        let projects = if let Some(db) = self.projects {
            let tx = db.unchecked_transaction().available()?;
            let rows = projects_db::list_for(&tx, profile, false).available()?;
            tx.commit().available()?;
            rows
        } else {
            vec![]
        };
        let db = match store {
            ProfileStore::Open(db) => db,
            ProfileStore::Empty => {
                return project_tree::web_tree(&projects, vec![], limit, session_limit)
                    .map_err(|_| 503)
            }
            _ => return Err(503),
        };
        let tx = db.unchecked_transaction().available()?;
        let history = History {
            db: &tx,
            profile,
            now: self.sessions.now,
        };
        let rows = history.collection_rows(&json!({"order":"recent","archived":"exclude"}))?;
        let mut tree =
            project_tree::web_tree(&projects, rows, limit, session_limit).map_err(|_| 503u16)?;
        // Load preview text only for rows that are actually returned.
        for project in tree["projects"].as_array_mut().ok_or(503u16)? {
            for preview in project["previewSessions"].as_array_mut().ok_or(503u16)? {
                history.decorate(preview, false)?
            }
        }
        tx.commit().available()?;
        Ok(tree)
    }
    fn selected<'a>(
        &'a self,
        target: &'a str,
    ) -> impl Iterator<Item = (&'a String, &'a ProfileStore<'a>)> {
        self.sessions
            .profiles
            .iter()
            .filter(move |(name, _)| target == "all" || target == name.as_str())
    }
    fn trees(&self, target: &str, args: &Value) -> Value {
        let limit = args["preview_limit"].as_i64().unwrap_or(3).clamp(0, 200) as usize;
        let session_limit = args["session_limit"]
            .as_i64()
            .unwrap_or(2000)
            .clamp(0, 10000) as usize;
        let mut result = ProjectIndex::default();
        for (name, store) in self.selected(target) {
            match self.one_tree(name, *store, limit, session_limit) {
                Ok(tree) => result.include(tree, limit),
                Err(_) => result
                    .errors
                    .push(json!({"profile":name,"error":"project tree unavailable"})),
            }
        }
        result.finish()
    }
    fn links(&self, target: &str, body: &Value) -> Response {
        let ids = requested_ids(body)?;
        let mut found = BTreeMap::new();
        if !ids.is_empty() {
            for (name, store) in self.selected(target) {
                let ProfileStore::Open(db) = store else {
                    continue;
                };
                // Keep failed profile reads from publishing partial results.
                let mut local = BTreeMap::new();
                if visit_pr_outputs(db, name, &ids, |id, content| {
                    if let Some(value) = announcement(content) {
                        local.insert(id.to_string(), value);
                    }
                })
                .is_ok()
                {
                    found.extend(local);
                }
            }
        }
        Ok(json!({"pull_requests":found,"scanned":ids}))
    }
}
impl Host for ProfileProjects<'_> {
    fn authorize(&self, call: &Invocation<'_>) -> bool {
        let route = call.request.route;
        if selector(route.operation).is_some() {
            return self.sessions.authorize(call);
        }
        matches!(
            (route.method, route.operation),
            ("GET", "get_profiles_projects_tree")
                | ("POST", "post_profiles_sessions_pull_requests")
        ) && call.principal.is_some_and(|p| {
            p.valid()
                && matches!(p.source, Source::Session | Source::Native | Source::Bearer)
                && p.profile.as_deref().is_none_or(|own| {
                    own != "all" && call.request.query.get("profile").is_some_and(|s| s == own)
                })
        })
    }
    fn invoke(&self, call: Invocation<'_>) -> Response {
        if !self.authorize(&call) {
            return Err(403);
        }
        if !self.sessions.now.is_finite() {
            return Err(503);
        }
        let args = call.arguments()?;
        let target = args["profile"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("all");
        match call.request.route.operation {
            "get_profiles_projects_tree" => Ok(self.trees(target, &args)),
            "post_profiles_sessions_pull_requests" => self.links(target, call.json.ok_or(422u16)?),
            _ => self.sessions.invoke(call),
        }
    }
}
