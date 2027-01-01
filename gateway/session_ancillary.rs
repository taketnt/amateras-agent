//! Ancillary controls on an authenticated, subscribed session.
use super::session_controls::{denied, fields, invalid, text, AuthorityConnection, ControlResult};
use crate::{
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
    collections::HashSet,
    io::{Read, Seek, SeekFrom},
};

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
    let mut owned = HashSet::new();
    loop {
        let count = owned.len();
        for rec in records {
            if rec["store_key"] != store_key {
                continue;
            }
            let Some(id) = rec["subagent_id"].as_str().filter(|s| !s.is_empty()) else {
                continue;
            };
            if rec["owner_agent_session_id"]
                .as_str()
                .is_some_and(|k| lineage.iter().any(|v| v == k))
                || rec["parent_id"].as_str().is_some_and(|k| owned.contains(k))
            {
                owned.insert(id);
            }
        }
        if count == owned.len() {
            break;
        }
    }
    records
        .iter()
        .filter(|r| {
            r["store_key"] == store_key
                && r["subagent_id"]
                    .as_str()
                    .is_some_and(|id| owned.contains(id))
        })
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
    let views:Vec<_>=prompts.map(|(_,v)|{
        let mut item=json!({"request_id":v["prompt_id"],"command":v["command"],"description":v["description"],
            "choices":v["choices"],"allow_permanent":v["choices"].as_array().is_some_and(|a|a.iter().any(|x|x=="always"))});
        if let Some(kind)=v.get("approval_kind"){item["kind"]=kind.clone();}
        if let Some(jobs)=v.get("jobs"){item["jobs"]=jobs.clone();}
        item
    }).collect();
    Ok(json!({"approvals":views}))
}

pub fn process_snapshot(
    checkpoints: &[Checkpoint],
    route: &str,
    lineage: &[String],
    subagents: &[&Value],
) -> Vec<Value> {
    let mut keys: HashSet<_> = lineage
        .iter()
        .map(String::as_str)
        .filter(|s| !s.is_empty())
        .collect();
    let mut owners = keys.clone();
    if !route.is_empty() {
        keys.insert(route);
    }
    owners.extend(
        subagents
            .iter()
            .filter_map(|r| r["subagent_id"].as_str())
            .filter(|s| !s.is_empty()),
    );
    checkpoints.iter().filter(|row|{
        let owner=if row.owner.task_id.is_empty(){&row.task_id}else{&row.owner.task_id};
        keys.contains(row.owner.session_key.as_str()) && owners.contains(owner.as_str())
    }).map(|row|{
        let start=row.output.chars().count().saturating_sub(32768);
        json!({"session_id":row.key.id,"command":row.command.chars().take(200).collect::<String>(),
            "status":if row.running(){"running"}else{"exited"},
            "exit_code":row.exit.as_ref().and_then(|v|v.code),"started_epoch":row.started_at,
            "completion_reason":row.exit.as_ref().map(|e|&e.reason),"output_tail":row.output.chars().skip(start).collect::<String>()})
    }).collect()
}

/// Check ownership against the current registry as well as the subscribed session snapshot.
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
    let visible = registry
        .list_sessions(caller)
        .map_err(AuthorityRefusal::new)?;
    let mut killed = 0;
    for row in visible {
        let Some(id) = row["session_id"].as_str() else {
            continue;
        };
        if requested.is_some_and(|v| v != id) || !owned.iter().any(|v| v["session_id"] == id) {
            continue;
        }
        if !single && row["status"] != "running" {
            continue;
        }
        registry
            .kill_process(caller, id)
            .map_err(AuthorityRefusal::new)?;
        killed += 1;
    }
    if single && killed == 0 {
        return Err(AuthorityRefusal::new("process_not_found"));
    }
    Ok(json!({"killed":killed}))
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

pub fn show_tools(
    c: &AuthorityConnection,
    p: &Value,
    tools: &[Value],
    group: impl Fn(&str) -> Option<String>,
) -> ControlResult {
    fields(p, &["session_id", "profile"])?;
    c.session(p, "session:read")?;
    let mut sections = std::collections::BTreeMap::<String, Vec<Value>>::new();
    let mut functions = tools
        .iter()
        .filter_map(|tool| {
            let function = &tool["function"];
            Some((
                function["name"].as_str()?,
                function["description"].as_str().unwrap_or(""),
            ))
        })
        .collect::<Vec<_>>();
    functions.sort_by_key(|(name, _)| *name);
    for (name, text) in functions {
        let first = text.lines().next().unwrap_or("");
        let description = first.find(". ").map(|i| &first[..i + 1]).unwrap_or(first);
        sections
            .entry(group(name).unwrap_or_else(|| "unknown".into()))
            .or_default()
            .push(json!({"name":name,"description":description}));
    }
    Ok(
        json!({"sections":sections.into_iter().map(|(name,tools)|json!({"name":name,"tools":tools})).collect::<Vec<_>>()}),
    )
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
