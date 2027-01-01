//! Ancillary controls on an authenticated, subscribed session.
use super::session_controls::{denied, fields, invalid, text, AuthorityConnection, ControlResult};
use crate::{
    agent::subagents::registry::{Instance, SpawnTree},
    persistence::{
        core::errors::AuthorityRefusal,
        sqlite::{authority::_local, conversation::_store::sql_common::resume_lineage_ids},
    },
    terminal_backends::process_registry::{Checkpoint, ProcessHost, ProcessRegistry},
    tools::process_registry_access::Caller,
};
use rusqlite::Connection;
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    io::{Read, Seek, SeekFrom},
};

pub(crate) fn job_capability(method: &str) -> Option<&'static str> {
    match method {
        "process.list" | "subagent.list" | "subagent.tail" => Some("session:read"),
        "process.stop" | "process.kill" | "subagent.steer" | "subagent.interrupt" => {
            Some("session:control")
        }
        _ => None,
    }
}

pub const METHODS: [&str; 14] = [
    "session.control.read",
    "process.list",
    "subagent.list",
    "subagent.tail",
    "approval.pending",
    "approval.received",
    "process.stop",
    "process.kill",
    "reload.mcp",
    "file.attach",
    "tools.show",
    "skills.reload",
    "subagent.steer",
    "subagent.interrupt",
];

pub fn physical_target(db: &Connection, sid: &str, local: bool) -> ControlResult<String> {
    if !local {
        return Ok(sid.to_owned());
    }
    let receipt =
        _local::receipt(db, sid).map_err(|_| AuthorityRefusal::new("storage_unavailable"))?;
    Ok(receipt.current_target().0)
}
pub fn compression_lineage(db: &Connection, sid: &str) -> ControlResult<Vec<String>> {
    resume_lineage_ids(db, sid).map_err(|_| AuthorityRefusal::new("storage_unavailable"))
}
pub fn subagent_row(record: &Value) -> Value {
    let mut row = json!({});
    for k in [
        "subagent_id",
        "parent_id",
        "depth",
        "goal",
        "delegation_id",
        "task_index",
        "model",
        "started_at",
        "status",
        "tool_count",
        "last_tool",
        "accepting_steer",
    ] {
        row[k] = record[k].clone();
    }
    row["started_at"] = crate::agent::subagents::registry::snapshot_started_at(record);
    row["child_session_id"] = json!(record["agent"]["session_id"]
        .as_str()
        .filter(|v| !v.is_empty()));
    row
}

/// Input records and the store identity are supplied by the live owner, never the RPC body.
pub fn subagent_records<'a>(
    records: &'a [Value],
    store_key: &str,
    lineage: &[String],
) -> Vec<&'a Value> {
    if store_key.is_empty() {
        return vec![];
    }
    let roots: HashSet<_> = lineage
        .iter()
        .map(String::as_str)
        .filter(|s| !s.is_empty())
        .collect();
    let mut by_parent: HashMap<&str, Vec<&str>> = HashMap::new();
    let mut pending = Vec::new();
    let mut active = Vec::new();
    let mut unique = HashSet::new();
    for row in records.iter().filter(|r| r["store_key"] == store_key) {
        let Some(id) = row["subagent_id"].as_str().filter(|v| !v.is_empty()) else {
            continue;
        };
        if !unique.insert(id) {
            return vec![];
        }
        active.push((id, row));
        if row["owner_agent_session_id"]
            .as_str()
            .is_some_and(|s| roots.contains(s))
        {
            pending.push(id)
        }
        if let Some(parent) = row["parent_id"].as_str() {
            by_parent.entry(parent).or_default().push(id)
        }
    }
    // Walk each edge once even when the registry is in reverse spawn order.
    let mut owned = HashSet::new();
    while let Some(id) = pending.pop() {
        if owned.insert(id) {
            if let Some(children) = by_parent.remove(id) {
                pending.extend(children)
            }
        }
    }
    active
        .into_iter()
        .filter_map(|(id, row)| owned.contains(id).then_some(row))
        .collect()
}

pub fn read_tail_file(subagent: &str, stream: &mut (impl Read + Seek)) -> Value {
    let mut answer = json!({"subagent_id":subagent,"available":false,"text":"","truncated":false});
    let Ok(size) = stream.seek(SeekFrom::End(0)) else {
        return answer;
    };
    if stream
        .seek(SeekFrom::Start(size.saturating_sub(16384)))
        .is_err()
    {
        return answer;
    }
    let mut bytes = vec![];
    if stream.take(16384).read_to_end(&mut bytes).is_err() {
        return answer;
    }
    let mut text = String::new();
    let mut remaining = bytes.as_slice();
    while !remaining.is_empty() {
        match std::str::from_utf8(remaining) {
            Ok(v) => {
                text.push_str(v);
                break;
            }
            Err(e) => {
                let end = e.valid_up_to();
                text.push_str(std::str::from_utf8(&remaining[..end]).unwrap_or(""));
                let Some(length) = e.error_len() else { break };
                remaining = &remaining[end + length..];
            }
        }
    }
    answer["available"] = json!(true);
    answer["text"] = json!(text);
    answer["truncated"] = json!(size > 16384);
    answer
}
pub fn subagent_control(
    c: &AuthorityConnection,
    p: &Value,
    steer: bool,
    owned: &[&Value],
    action: impl FnOnce(&Value, Option<&str>) -> bool,
) -> ControlResult {
    if steer {
        fields(p, &["session_id", "profile", "subagent_id", "text"])?;
    } else {
        fields(p, &["session_id", "profile", "subagent_id"])?;
    }
    c.session(p, "session:control")?;
    let id = text(&p["subagent_id"])?;
    let child = owned.iter().copied().find(|r| r["subagent_id"] == id);
    if steer {
        let message = text(&p["text"])?;
        let queued =
            child.is_some_and(|r| r["accepting_steer"] == true && action(r, Some(message)));
        Ok(json!({"status":if queued{"queued"}else{"rejected"},"subagent_id":id,"text":message}))
    } else {
        Ok(json!({"found":child.is_some_and(|r|action(r,None)),"subagent_id":id}))
    }
}
pub fn approvals(
    c: &AuthorityConnection,
    p: &Value,
    pending: &[(String, Value)],
    ack: bool,
    acknowledge: impl FnOnce(&str, &str) -> bool,
) -> ControlResult {
    c.session(p, "session:read")?;
    let mut prompts = pending.iter().filter(|(_, v)| v["kind"] == "approval");
    if ack {
        fields(p, &["session_id", "profile", "request_id"])?;
        let id = text(&p["request_id"])?;
        let received = prompts
            .find(|(_, v)| v["prompt_id"] == id)
            .is_some_and(|(route, _)| acknowledge(route, id));
        return Ok(json!({"acknowledged":received}));
    }
    fields(p, &["session_id", "profile"])?;
    let views: Vec<_> = prompts.map(|(_, v)| approval_view(v)).collect();
    Ok(json!({"approvals":views}))
}

/// Do not copy the live prompt wholesale. Routing, file edits and effects are
/// outside the approval replay contract.
pub(crate) fn approval_view(v: &Value) -> Value {
    let mut item = json!({"request_id":v["prompt_id"],"command":v["command"].as_str().unwrap_or_default(),
        "description":v["description"].as_str().unwrap_or_default(),
        "choices":v["choices"],"allow_permanent":v["choices"].as_array().is_some_and(|a|a.iter().any(|x|x=="always"))});
    if let Some(kind) = v.get("approval_kind") {
        item["kind"] = kind.clone();
    }
    if let Some(jobs) = v.get("jobs") {
        item["jobs"] = jobs.clone();
    }
    item
}

pub fn process_snapshot(
    checkpoints: &[Checkpoint],
    route: &str,
    lineage: &[String],
    subagents: &[&Value],
) -> Vec<Value> {
    let scope = ProcessScope::new(route, lineage, subagents, None);
    checkpoints
        .iter()
        .filter(|r| scope.contains(r))
        .map(process_row)
        .collect()
}

struct ProcessScope<'a> {
    keys: HashSet<&'a str>,
    owners: HashSet<&'a str>,
}
impl<'a> ProcessScope<'a> {
    fn new(
        route: &'a str,
        lineage: &'a [String],
        subagents: &[&'a Value],
        agent: Option<&'a str>,
    ) -> Self {
        let mut keys: HashSet<_> = lineage
            .iter()
            .map(String::as_str)
            .filter(|s| !s.is_empty())
            .collect();
        let mut owners = keys.clone();
        if !route.is_empty() {
            keys.insert(route);
        }
        owners.extend(agent.filter(|s| !s.is_empty()));
        owners.extend(
            subagents
                .iter()
                .filter_map(|r| r["subagent_id"].as_str())
                .filter(|s| !s.is_empty()),
        );
        Self { keys, owners }
    }
    fn contains(&self, row: &Checkpoint) -> bool {
        let owner = if row.owner.task_id.is_empty() {
            &row.task_id
        } else {
            &row.owner.task_id
        };
        self.keys.contains(row.owner.session_key.as_str()) && self.owners.contains(owner.as_str())
    }
}
fn process_row(row: &Checkpoint) -> Value {
    let start = row
        .output
        .char_indices()
        .rev()
        .nth(32767)
        .map_or(0, |(i, _)| i);
    json!({"session_id":row.key.id,"command":row.command.chars().take(200).collect::<String>(),
        "status":if row.running(){"running"}else{"exited"},
        "exit_code":row.exit.as_ref().and_then(|v|v.code),"started_epoch":row.started_at,
        "exited_at":null,"completion_reason":row.exit.as_ref().map(|e|&e.reason),"output_tail":&row.output[start..]})
}

fn stop_matching<H: ProcessHost>(
    registry: &mut ProcessRegistry<H>,
    caller: &Caller,
    requested: Option<&str>,
    owns: impl Fn(&Checkpoint) -> bool,
) -> ControlResult {
    let keys: Vec<_> = registry
        .visible_checkpoints(caller)
        .map_err(AuthorityRefusal::new)?
        .filter(|r| owns(r) && requested.map_or_else(|| r.running(), |id| r.key.id == id))
        .map(|r| r.key.clone())
        .collect();
    if requested.is_some() {
        let key = keys
            .first()
            .ok_or_else(|| AuthorityRefusal::new("process_not_found"))?;
        return registry
            .stop_selected(caller, key, true)
            .map_err(AuthorityRefusal::new);
    }
    let killed = keys
        .iter()
        .filter(|key| registry.stop_selected(caller, key, false).is_ok())
        .count();
    Ok(json!({"killed":killed}))
}

pub fn stop_processes<H: ProcessHost>(
    c: &AuthorityConnection,
    p: &Value,
    registry: &mut ProcessRegistry<H>,
    caller: &Caller,
    owned: &[Value],
    single: bool,
) -> ControlResult {
    c.session(p, "session:control")?;
    let requested = if single {
        fields(p, &["session_id", "profile", "process_id"])?;
        Some(text(&p["process_id"])?)
    } else {
        fields(p, &["session_id", "profile"])?;
        None
    };
    stop_matching(registry, caller, requested, |r| {
        owned.iter().any(|v| v["session_id"] == r.key.id)
    })
}
pub fn attach_file(
    c: &AuthorityConnection,
    p: &Value,
    reachable: impl FnOnce(&str) -> bool,
    stage: impl FnOnce(&str, &Value) -> ControlResult,
) -> ControlResult {
    fields(
        p,
        &[
            "session_id",
            "profile",
            "path",
            "data_url",
            "name",
            "staged_upload",
        ],
    )?;
    let sid = c.session(p, "session:submit")?;
    if p.as_object()
        .unwrap()
        .iter()
        .any(|(k, v)| k != "staged_upload" && !v.is_string())
    {
        return Err(invalid());
    }
    if !p["staged_upload"].is_null() {
        let home = text(&p["staged_upload"]["profile_home"])?;
        if !reachable(home) {
            return Err(denied());
        }
    }
    stage(sid, p)
}

/// Project only the public first line. Never send parameters, handler
/// metadata, environment requirements or search hints over tools.show.
pub(crate) fn tool_sections<'a>(
    rows: impl IntoIterator<Item = (&'a str, &'a str, &'a str)>,
) -> Value {
    let mut groups = std::collections::BTreeMap::<&str, Vec<(&str, &str)>>::new();
    let mut total = 0usize;
    for (group, name, description) in rows {
        let first = description.lines().next().unwrap_or_default();
        let sentence = first.find(". ").map_or(first, |i| &first[..=i]);
        let group = if group.is_empty() { "unknown" } else { group };
        groups.entry(group).or_default().push((name, sentence));
        total += 1;
    }
    let sections: Vec<_> = groups
        .into_iter()
        .map(|(name, mut entries)| {
            entries.sort_by_key(|(tool, _)| *tool);
            let tools: Vec<_> = entries
                .into_iter()
                .map(|(name, description)| json!({"name":name,"description":description}))
                .collect();
            json!({"name":name,"tools":tools})
        })
        .collect();
    json!({"sections":sections,"total":total})
}

pub fn show_tools(
    c: &AuthorityConnection,
    p: &Value,
    tools: &[Value],
    group: impl Fn(&str) -> Option<String>,
) -> ControlResult {
    fields(p, &["session_id", "profile"])?;
    c.session(p, "session:read")?;
    let rows: Vec<_> = tools
        .iter()
        .filter_map(|tool| {
            let function = &tool["function"];
            let name = function["name"].as_str().filter(|s| !s.is_empty())?;
            Some((
                group(name).unwrap_or_default(),
                name,
                function["description"].as_str().unwrap_or_default(),
            ))
        })
        .collect();
    Ok(tool_sections(
        rows.iter()
            .map(|(group, name, desc)| (group.as_str(), *name, *desc)),
    ))
}

use crate::{
    approval::context::ApprovalContext,
    tools::{
        registry::{Selection, ToolRegistry},
        schemas::{get_tool_definitions, BuildOptions, SchemaHost},
    },
};

/// Prepare the catalog on the owner lane when no resident selection is
/// available. Use the already committed launch/refresh policy so no request
/// can override a session's workspace, profile, platform or tool choices.
pub fn policy_tool_selection(
    policy: &Value,
    registry: &mut ToolRegistry,
    ctx: &ApprovalContext,
    options: &BuildOptions,
    host: &dyn SchemaHost,
) -> ControlResult<Selection> {
    use super::session_policy::{decode, restore_policy};
    use crate::tools::toolsets::Toolsets;
    let policy = restore_policy(policy).map_err(AuthorityRefusal::new)?;
    if policy["platform"] != ctx.platform || ctx.session_key.trim().is_empty() {
        return Err(denied());
    }
    let mut config = decode(&policy, "config_json").map_err(AuthorityRefusal::new)?;
    // Resolve MCP server aliases without implicitly adding profile servers.
    // An explicit empty choice stays empty even when the profile has defaults.
    config["platform_toolsets"] = json!({(ctx.platform.as_str()):policy["toolsets"]});
    let catalog = Toolsets::for_session(registry, &ctx.session_key);
    let mut build = options.clone();
    build.selection = catalog.for_platform(&config, &ctx.platform, false);
    build
        .selection
        .disabled
        .extend(options.selection.disabled.iter().cloned());
    if options.selection.enabled.is_some() {
        let allowed = catalog.select_tool_names(&options.selection, &ctx.platform);
        build.dropped.extend(
            registry
                .get_all_tool_names(&ctx.session_key)
                .difference(&allowed)
                .cloned(),
        );
    }
    if policy["source"] == "oneshot" || ctx.single_query {
        build.selection.disabled.insert("clarify".into());
    }
    // A server can remain registered while a profile filter changes. Apply
    // that filter to the original MCP tool name before probing availability.
    for (name, entry) in registry.get_all_entries(&ctx.session_key) {
        if let crate::tools::registry::Owner::Mcp { server, tool } = &entry.owner {
            let raw = &config["mcp_servers"][server]["tools"];
            if crate::hermes_cli::mcp_config::normalize_mcp_tools_filter(raw).is_err()
                || !crate::tools::mcp::models::ToolFilterPolicy::from_raw(raw).allows(tool)
            {
                build.dropped.insert(name);
            }
        }
    }
    build.skip_tool_search_assembly = true;
    get_tool_definitions(registry, ctx, &build, host)
        .map(|d| d.selection)
        .map_err(|_| AuthorityRefusal::new("invalid_result"))
}

/// Identity supplied by the session owner. A registry key can be a route,
/// distinct from the public session id. Both must still match the live lease.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolScope {
    pub profile: String,
    pub subject: String,
    pub session: String,
    pub registry_key: String,
    pub platform: String,
    pub generation: u64,
}

/// Borrow a published selection, including deferred tools omitted by search
/// assembly. No probe, schema callback, tool or provider runs on a read.
pub struct SessionTools<'a> {
    pub scope: &'a ToolScope,
    pub registry: &'a ToolRegistry,
    pub context: &'a ApprovalContext,
    pub selection: &'a Selection,
    pub current: &'a dyn Fn(&ToolScope) -> bool,
}
impl SessionTools<'_> {
    pub fn show(
        &self,
        a: &AuthorityConnection,
        p: &Value,
        owner: impl Fn() -> ControlResult<()>,
    ) -> ControlResult {
        fields(p, &["session_id", "profile"])?;
        self.read(a, p, owner, || self.sections(None))
    }

    pub(crate) fn read(
        &self,
        a: &AuthorityConnection,
        p: &Value,
        owner: impl Fn() -> ControlResult<()>,
        project: impl FnOnce() -> Value,
    ) -> ControlResult {
        let sid = a.session(p, "session:read")?;
        let scope = self.scope;
        let ctx = self.context;
        if sid != scope.session
            || a.profile() != scope.profile
            || a.subject() != scope.subject
            || scope.registry_key.trim().is_empty()
            || ctx.session_key != scope.registry_key
            || scope.platform.trim().is_empty()
            || ctx.platform != scope.platform
            || (!ctx.session_id.is_empty() && ctx.session_id != sid)
        {
            return Err(denied());
        }
        let check = || {
            owner()?;
            if !self.selection.current(self.registry, ctx) || !(self.current)(scope) {
                return Err(AuthorityRefusal::new("stale_generation"));
            }
            Ok(())
        };
        check()?;
        let result = project();
        check()?;
        Ok(result)
    }

    pub(crate) fn sections(&self, visible: Option<&crate::tools::registry::Names>) -> Value {
        let ctx = self.context;
        let rows = self
            .selection
            .definitions
            .iter()
            .filter(|(name, _)| visible.is_none_or(|names| names.contains(*name)))
            .map(|(name, definition)| {
                let group = self
                    .registry
                    .get_toolset_for_tool(name, &ctx.session_key)
                    .unwrap_or("unknown");
                (
                    group,
                    name.as_str(),
                    definition["description"].as_str().unwrap_or_default(),
                )
            });
        tool_sections(rows)
    }
}
pub fn reload_skills(
    c: &AuthorityConnection,
    p: &Value,
    rescan: impl FnOnce(&str) -> ControlResult,
) -> ControlResult {
    fields(p, &["session_id", "profile"])?;
    let sid = c.session(p, "session:control")?;
    let result = rescan(sid)?;
    let mut lines = vec!["Reloading skills...".to_owned()];
    for (k, label) in [("added", "Added skills:"), ("removed", "Removed skills:")] {
        if let Some(items) = result[k].as_array().filter(|a| !a.is_empty()) {
            lines.push(label.into());
            for item in items {
                lines.push(format!("  - {}", item["name"].as_str().unwrap_or("")));
            }
        }
    }
    if lines.len() == 1 {
        lines.push("No new skills detected.".into());
    }
    lines.push(format!(
        "{} skill(s) available",
        result["total"].as_u64().unwrap_or_default()
    ));
    Ok(json!({"output":lines.join("\n"),"result":result}))
}
pub fn read(
    c: &AuthorityConnection,
    p: &Value,
    method: &str,
    owned: &[&Value],
    processes: &[Value],
    control: impl FnOnce(&str) -> ControlResult,
    tail: impl FnOnce(&Value) -> ControlResult,
) -> ControlResult {
    if method == "subagent.tail" {
        fields(p, &["session_id", "profile", "subagent_id"])?;
    } else {
        fields(p, &["session_id", "profile"])?;
    }
    let sid = c.session(p, "session:read")?;
    match method {
        "session.control.read" => Ok(json!({"control":control(sid)?})),
        "process.list" => Ok(json!({"processes":processes})),
        "subagent.list" => Ok(
            json!({"subagents":owned.iter().map(|r|subagent_row(r)).collect::<Vec<_>>(),
            "delegations":[],"outcomes":[]}),
        ),
        "subagent.tail" => {
            let id = text(&p["subagent_id"])?;
            match owned.iter().find(|r| r["subagent_id"] == id) {
                Some(record) => tail(record),
                None => Ok(json!({"subagent_id":id,"available":false,"text":"","truncated":false})),
            }
        }
        _ => Err(invalid()),
    }
}

crate::hermes_cli::config::readers! {
    Config {
        agent_disabled_toolsets ["agent", "disabled_toolsets"],
    }
}

crate::native::inputs::fields! {
    Params {
        data_url => "",
        name => "",
        path => "",
        process_id,
        request_id,
        rev,
        staged_upload,
        subagent_id,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Item {
        name => "",
    }
    Record {
        accepting_steer,
        agent,
        owner_agent_session_id,
    }
    Result {
        total || 0,
    }
}

pub const TAIL_BYTES: usize = 16384;
pub const PROCESS_TAIL_CHARS: usize = 32768;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Config {
        agent || {},
    }
}

crate::native::inputs::required! {
    Item {
        function,
    }
    Params {
        process_id,
        request_id,
        subagent_id,
        text,
    }
    Prompt {
        approval_kind,
        command,
        jobs,
        kind,
        prompt_id,
    }
    Result {
        added,
    }
    Row {
        parent_session_id,
    }
    Tool {
        function,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Params {
        rev ["rev"],
    }
    Prompt {
        approval_kind ["approval_kind"],
        jobs ["jobs"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    StagedUpload {
        profile_home,
    }
}

crate::native::inputs::assign! {
    Session {
        set_attachment_own_home ["attachment_own_home"],
    }
}

use super::session_policy_refresh::{RefreshMode, RefreshOwner, RefreshSession};
use crate::persistence::authority::runtime::{PickScope, RefreshRuntime};
use std::collections::BTreeSet;

#[derive(Clone, Default)]
pub struct McpOutcome {
    pub added: BTreeSet<String>,
    pub removed: BTreeSet<String>,
    pub ready: BTreeSet<String>,
    pub failed: BTreeSet<String>,
    pub notes: Vec<String>,
}
pub trait ReloadOwner: RefreshOwner {
    fn approval_config(&self, profile: &str) -> ControlResult<Value>;
    fn save_reload_preference(&mut self, profile: &str, key: &str, value: bool) -> bool;
    /// Reconcile only this profile without interactive sign-in. Only manual
    /// reloads may bypass connection backoff or wake disconnected servers.
    fn reconcile_mcp(&mut self, profile: &str, manual: bool) -> ControlResult<McpOutcome>;
    fn refresh_cached_agents(&mut self, profile: &str);
}

impl<R: RefreshRuntime, H: ReloadOwner> RefreshSession<'_, R, H> {
    pub fn reload_mcp(&mut self, p: &Value) -> ControlResult {
        use super::{
            session_config::mcp_revision, session_mutations::mutation_error, session_policy::decode,
        };
        use crate::approval::slash_confirm::{
            mcp_reload_choice, mcp_reload_opt_out, mcp_reload_refusal,
        };
        fields(
            p,
            &[
                "session_id",
                "profile",
                "confirm",
                "always",
                "answer",
                "rev",
            ],
        )?;
        self.actor.authorize("session:control", p)?;
        if self.actor.profile() != self.profile {
            return Err(denied());
        }
        let sid = match &p["session_id"] {
            Value::Null => None,
            Value::String(s) if s.is_empty() => None,
            _ => Some(self.actor.session(p, "session:control")?),
        };
        let scope = |s| PickScope {
            epoch: self.epoch,
            profile: self.profile,
            principal: self.actor.subject(),
            sid: s,
        };
        if let Some(s) = sid {
            self.host.authorize_refresh(self.actor, s)?;
            self.store.pick_state(scope(s)).map_err(mutation_error)?;
        } else {
            self.store
                .assert_refresh_epoch(self.epoch)
                .map_err(mutation_error)?;
        }
        let choice = mcp_reload_choice(p);
        let cfg = if choice.is_none() {
            self.host.approval_config(self.profile)?
        } else {
            Value::Null
        };
        if let Some(result) = mcp_reload_refusal(choice.as_deref(), &cfg) {
            return Ok(result);
        }
        let mut outcome = self
            .host
            .reconcile_mcp(self.profile, p.get("rev").is_none())?;
        self.store
            .assert_refresh_epoch(self.epoch)
            .map_err(mutation_error)?;
        if let Some(s) = sid {
            self.host.authorize_refresh(self.actor, s)?;
        }
        let (saved, line) = mcp_reload_opt_out(choice.as_deref(), |k, v| {
            self.host.save_reload_preference(self.profile, k, v)
        });
        outcome.added.retain(|s| !outcome.failed.contains(s));
        self.host.refresh_cached_agents(self.profile);
        let mut result = json!({"status":"reloaded"});
        let mut held = String::new();
        let mut note = "";
        if let Some(s) = sid {
            let status = match self.refresh(s, RefreshMode::Mcp) {
                Ok(Some(_)) => {
                    note = "; this chat's tools changed for its next turn";
                    "applied"
                }
                Ok(None) => "unchanged",
                Err(e)
                    if matches!(
                        e.reason.as_str(),
                        "session_busy" | "unknown_execution" | "revision_conflict"
                    ) =>
                {
                    note="; this chat is busy: its new tools apply once the turn finishes and reload runs again or the chat is reopened";
                    "busy"
                }
                Err(e) => return Err(e),
            };
            let state = self
                .store
                .pick_state(PickScope {
                    epoch: self.epoch,
                    profile: self.profile,
                    principal: self.actor.subject(),
                    sid: s,
                })
                .map_err(mutation_error)?;
            let config = decode(&state.policy, "config_json").map_err(AuthorityRefusal::new)?;
            if p["rev"].as_str().is_some_and(|s| !s.is_empty()) {
                held = mcp_revision(&config);
                result["loaded_rev"] = json!(held)
            }
            let enabled = crate::tools::toolsets::enabled_mcp_server_names(&config);
            let servers: BTreeSet<_> = state.policy["toolsets"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .filter(|name| {
                    enabled.contains(*name)
                        && outcome.ready.contains(*name)
                        && !outcome.failed.contains(*name)
                })
                .collect();
            result["session"] = json!(status);
            result["session_servers"] = json!(servers);
        }
        let join = |set: &BTreeSet<String>| set.iter().cloned().collect::<Vec<_>>().join(", ");
        if !outcome.failed.is_empty() {
            if result["session"] != "applied"
                && outcome.added.is_empty()
                && outcome.removed.is_empty()
                && (held.is_empty() || p["rev"] != held)
            {
                let prefix = match (choice.as_deref(), saved) {
                    (Some("always"), true) => "confirm prompt now off; ",
                    (Some("always"), false) => "confirm prompt still on (opt-out not saved); ",
                    _ => "",
                };
                return Err(AuthorityRefusal::with_context(
                    "mcp_servers_unavailable",
                    Some("mcp_servers"),
                    Some(&format!(
                        "{prefix}did not connect: {}",
                        join(&outcome.failed)
                    )),
                ));
            }
            result["unavailable"] = json!(outcome.failed);
        }
        if saved {
            result["opted_out"] = json!(true)
        }
        let mut changes = vec![];
        for (k, v) in [("added", &outcome.added), ("removed", &outcome.removed)] {
            if !v.is_empty() {
                changes.push(format!("{k}: {}", join(v)))
            }
        }
        if changes.is_empty() {
            changes.push("no server changes".into())
        }
        let mut messages = vec![format!(
            "MCP servers reconciled ({}){note}",
            changes.join(", ")
        )];
        messages.extend(outcome.notes);
        if !line.is_empty() {
            messages.push(line.into())
        }
        result["message"] = json!(messages.join("\n"));
        Ok(result)
    }
}

/// Live owner operations. Hold the route lease throughout dispatch. The host
/// must match the complete record (including generation) at each effect, and
/// open transcript streams from its registry, never from request paths.
pub trait JobOwner {
    type Transcript: Read + Seek;
    fn route_target(&self, route: &str) -> Option<&str>;
    fn records(&self) -> &[Value];
    /// Return the spawn snapshot from the same lease as records(). Once
    /// enabled, use an empty snapshot for an empty registry. None is reserved
    /// for legacy owners that already scope the live records themselves.
    fn spawn_tree(&self) -> Option<&SpawnTree> {
        None
    }
    fn transcript(&mut self, record: &Value) -> Option<Self::Transcript>;
    fn steer(&mut self, record: &Value, message: &str) -> ControlResult<bool>;
    fn interrupt(&mut self, record: &Value) -> ControlResult<bool>;
    /// Some(true) records an interrupt before registration. None denotes a
    /// store failure unless the child has registered in the meantime.
    fn stop_pending(&mut self, target: &str, id: &str) -> Option<bool>;
    fn stop_background(&mut self, route: &str, target: &str) -> ControlResult<usize>;
    fn finished(&self, lineage: &[String]) -> ControlResult<(Vec<Value>, Vec<Value>)>;
}

/// Construct per call from the serving profile, under its session lease.
/// A messaging route can outlive the conversation that first used it.
pub struct SessionJobs<'a, H: ProcessHost, D: JobOwner> {
    pub db: &'a Connection,
    pub profile: &'a str,
    pub subject: &'a str,
    pub session: &'a str,
    pub route: &'a str,
    pub local: bool,
    pub managed: bool,
    pub store_key: &'a str,
    pub agent_session: Option<&'a str>,
    pub caller: &'a Caller,
    pub registry: &'a mut ProcessRegistry<H>,
    pub owner: &'a mut D,
}

/// A bound spawn tree is authoritative. Unbound or superseded rows may not
/// regain access by supplying a matching parent_id or session label.
struct ChildScope<'a> {
    store: &'a str,
    route: &'a str,
    agent: Option<&'a str>,
    target: &'a str,
    lineage: Option<&'a [String]>,
}
impl ChildScope<'_> {
    fn children<'a>(&self, owner: &'a impl JobOwner) -> ControlResult<Vec<&'a Value>> {
        let records = owner.records();
        let mut ids = HashSet::new();
        for row in records.iter().filter(|r| r["store_key"] == self.store) {
            if let Some(id) = row["subagent_id"].as_str().filter(|s| !s.is_empty()) {
                if !ids.insert(id) {
                    return Err(stale_parent());
                }
            }
        }
        let agent = self.agent.filter(|s| !s.is_empty());
        if let Some(tree) = owner.spawn_tree() {
            let resident = tree.resident();
            if resident.map(|r| r.session.as_str()) != agent
                || resident.is_some_and(|r| r.store != self.store)
            {
                return Err(stale_parent());
            }
            return Ok(self.bound_children(records, tree));
        }
        // Older hosts supply pre-scoped records without allocation identities.
        if self.lineage.is_none() && agent.is_none() {
            return Ok(Vec::new());
        }
        let mut roots = self.lineage.unwrap_or_default().to_vec();
        roots.push(self.target.into());
        if let Some(s) = agent {
            roots.push(s.into())
        }
        Ok(subagent_records(records, self.store, &roots))
    }
    fn bound_children<'a>(&self, records: &'a [Value], tree: &SpawnTree) -> Vec<&'a Value> {
        let stored: HashSet<&str> = self
            .lineage
            .unwrap_or_default()
            .iter()
            .map(String::as_str)
            .filter(|s| !s.is_empty())
            .chain(self.lineage.map(|_| self.target))
            .collect();
        let resident = tree.resident().map(|r| r.instance);
        let active: Vec<_> = records
            .iter()
            .filter(|r| r["store_key"] == self.store)
            .filter_map(|r| {
                let instance = tree.child(
                    r["subagent_id"].as_str()?,
                    r["generation"].as_u64()?,
                    self.store,
                )?;
                Some((instance, r))
            })
            .collect();
        // First identify direct owners. Only roster reads may cross a
        // resident rebuild using the durable history or a route-specific marker.
        let mut owned = HashSet::new();
        for &(instance, row) in &active {
            if row["owner_agent_session_id"]
                .as_str()
                .is_some_and(|s| stored.contains(s))
                || tree.ancestors(instance).any(|node| {
                    Some(node.instance) == resident
                        || (node.fallback_route.as_deref() == Some(self.route)
                            && stored.contains(node.session.as_str()))
                })
            {
                owned.insert(instance);
            }
        }
        // A nested worker can precede its orchestrator in registry order.
        active
            .into_iter()
            .filter_map(|(instance, row)| {
                (owned.contains(&instance)
                    || tree
                        .ancestors(instance)
                        .any(|p| owned.contains(&p.instance)))
                .then_some(row)
            })
            .collect()
    }
}
fn stale_parent() -> AuthorityRefusal {
    AuthorityRefusal::new("stale_generation")
}
fn resident_identity(owner: &impl JobOwner) -> Option<Option<Instance>> {
    owner
        .spawn_tree()
        .map(|tree| tree.resident().map(|r| r.instance))
}

impl<H: ProcessHost, D: JobOwner> SessionJobs<'_, H, D> {
    fn check_route(&self, target: &str) -> ControlResult<()> {
        if self.route.is_empty()
            || target.is_empty()
            || self.owner.route_target(self.route) != Some(target)
        {
            return Err(AuthorityRefusal::new("stale_generation"));
        }
        if self.managed {
            return Err(AuthorityRefusal::new("unsupported_projection"));
        }
        if self.store_key.is_empty() {
            return Err(denied());
        }
        Ok(())
    }
    fn target(&self) -> ControlResult<String> {
        if !self.local {
            return Ok(self.session.into());
        }
        let binding = _local::receipt(self.db, self.session)
            .map_err(|_| AuthorityRefusal::new("storage_unavailable"))?;
        if binding.profile_id != self.profile
            || binding.principal_id != self.subject
            || binding.route != self.route
            || binding.session_id.0 != self.session
        {
            return Err(denied());
        }
        Ok(binding.current_target().0)
    }
    pub fn dispatch(&mut self, a: &AuthorityConnection, method: &str, p: &Value) -> ControlResult {
        let cap = job_capability(method).ok_or_else(invalid)?;
        let read_only = cap == "session:read";
        let sid = a.session(p, cap)?;
        if a.profile() != self.profile || a.subject() != self.subject || sid != self.session {
            return Err(denied());
        }
        let id = match method {
            "process.list" | "process.stop" | "subagent.list" => {
                fields(p, &["session_id", "profile"])?;
                None
            }
            "process.kill" => {
                fields(p, &["session_id", "profile", "process_id"])?;
                Some(text(&p["process_id"])?)
            }
            "subagent.tail" | "subagent.interrupt" | "subagent.steer" => {
                if method == "subagent.steer" {
                    fields(p, &["session_id", "profile", "subagent_id", "text"])?;
                    text(&p["text"])?;
                } else {
                    fields(p, &["session_id", "profile", "subagent_id"])?;
                }
                Some(text(&p["subagent_id"])?)
            }
            _ => return Err(invalid()),
        };
        let target = self.target()?;
        self.check_route(&target)?;
        let roster = method == "subagent.list";
        let lineage = if roster || method.starts_with("process.") {
            compression_lineage(self.db, &target)?
        } else {
            vec![]
        };
        let scope = ChildScope {
            store: self.store_key,
            route: self.route,
            target: &target,
            agent: self.agent_session,
            lineage: roster.then_some(&lineage),
        };
        let children = scope.children(self.owner)?;
        if method.starts_with("process.") {
            let scope = ProcessScope::new(self.route, &lineage, &children, self.agent_session);
            if read_only {
                let rows: Vec<_> = self
                    .registry
                    .visible_checkpoints(self.caller)
                    .map_err(AuthorityRefusal::new)?
                    .filter(|r| scope.contains(r))
                    .map(process_row)
                    .collect();
                return Ok(json!({"processes":rows}));
            }
            let mut reply = stop_matching(self.registry, self.caller, id, |r| scope.contains(r))?;
            if method == "process.stop" {
                self.check_route(&target)?;
                reply["delegations"] = json!(self.owner.stop_background(self.route, &target)?);
            }
            return Ok(reply);
        }
        if roster {
            let rows: Vec<_> = children.into_iter().map(subagent_row).collect();
            let (failed, outcomes) = self.owner.finished(&lineage).unwrap_or_default();
            return Ok(json!({"subagents":rows,"delegations":failed,"outcomes":outcomes}));
        }
        let id = id.ok_or_else(invalid)?;
        let child = children
            .into_iter()
            .find(|r| r["subagent_id"] == id)
            .cloned();
        match method {
            "subagent.tail" => {
                let stream = child.as_ref().and_then(|r| self.owner.transcript(r));
                Ok(match stream {
                    Some(mut stream) => read_tail_file(id, &mut stream),
                    None => json!({"subagent_id":id,"available":false,"truncated":false,"text":""}),
                })
            }
            "subagent.steer" => {
                let message = text(&p["text"])?;
                let queued = match child {
                    Some(r) if r["accepting_steer"] == true => self.owner.steer(&r, message)?,
                    _ => false,
                };
                Ok(
                    json!({"status":if queued{"queued"}else{"rejected"},"subagent_id":id,"text":message}),
                )
            }
            "subagent.interrupt" => {
                let found = match child {
                    Some(r) => self.owner.interrupt(&r)?,
                    None => {
                        let before = resident_identity(self.owner);
                        let recorded = if self.agent_session.is_some_and(|s| !s.is_empty()) {
                            self.owner.stop_pending(&target, id)
                        } else {
                            Some(false)
                        };
                        if self.target()? != target || resident_identity(self.owner) != before {
                            return Err(AuthorityRefusal::new("stale_generation"));
                        }
                        self.check_route(&target)?;
                        if recorded == Some(true) {
                            true
                        } else {
                            let now = scope
                                .children(self.owner)?
                                .into_iter()
                                .find(|r| r["subagent_id"] == id)
                                .cloned();
                            match now {
                                Some(r) => self.owner.interrupt(&r)?,
                                None => recorded
                                    .ok_or_else(|| AuthorityRefusal::new("storage_unavailable"))?,
                            }
                        }
                    }
                };
                Ok(json!({"found":found,"subagent_id":id}))
            }
            _ => Err(invalid()),
        }
    }
}
