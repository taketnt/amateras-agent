//! Session-specific discovery. Listing tools must not probe providers, evaluate
//! schema callbacks, or register commands on behalf of a client.
use super::{command_discovery::Catalog, method_ctx::Handler, methods_complete};
use crate::{
    gateway::{
        session_contract::AuthorityRefusal,
        session_controls::{denied, invalid, AuthorityConnection, ControlResult},
    },
    tools::registry::{Names, ToolRegistry},
};
use serde_json::{json, Value};
use std::collections::BTreeMap;
pub struct Discovery<'a> {
    workspace: Option<&'a std::path::Path>,
    index: super::methods_complete_helpers::FileIndex,
    subject: &'a str,
    profile: &'a str,
    session: Option<&'a str>,
    catalog: &'a Catalog,
    registry: &'a ToolRegistry,
    visible: &'a Names,
    enabled: &'a Names,
}
impl<'a> Discovery<'a> {
    pub fn new(
        subject: &'a str,
        profile: &'a str,
        session: Option<&'a str>,
        catalog: &'a Catalog,
        registry: &'a ToolRegistry,
        visible: &'a Names,
        enabled: &'a Names,
    ) -> Self {
        Self {
            workspace: None,
            index: Default::default(),
            subject,
            profile,
            session,
            catalog,
            registry,
            visible,
            enabled,
        }
    }
    /// Host-supplied frozen session policy only. Never trust the composer's cwd.
    pub fn with_workspace(mut self, cwd: &'a std::path::Path, terminal: &Value) -> Self {
        self.workspace = (self.session.is_some()
            && cwd.is_absolute()
            && terminal.is_object()
            && terminal.get("TERMINAL_ENV").is_none_or(Value::is_string)
            && crate::gateway::session_policy_refresh::terminal_uses_host_cwd(terminal))
        .then_some(cwd);
        self.index = Default::default();
        self
    }
    /// Resolve only a host-owned snapshot from session_policy::build_policy.
    /// Replacing it drops cached names even if the new snapshot is unavailable.
    pub fn with_session_policy(mut self, session: &str, policy: &'a Value) -> Self {
        self.workspace = None;
        self.index = Default::default();
        if session.is_empty() || self.session != Some(session) {
            return self;
        }
        let Some(cwd) = policy["cwd"].as_str() else {
            return self;
        };
        let Ok(terminal) = crate::gateway::session_policy::decode(policy, "terminal_json") else {
            return self;
        };
        if terminal.get("TERMINAL_CWD").is_some_and(|v| v != cwd) {
            return self;
        }
        self.with_workspace(std::path::Path::new(cwd), &terminal)
    }
    pub(super) fn session_id(&self) -> Option<&str> {
        self.session
    }
    fn bound(&self, actor: &AuthorityConnection) -> bool {
        actor.profile() == self.profile && actor.subject() == self.subject
    }
    fn tools(&self, method: &str) -> Value {
        let mut groups: BTreeMap<&str, Vec<(&str, &str)>> = BTreeMap::new();
        for (name, tool) in self
            .registry
            .get_all_entries(self.session.unwrap_or_default())
        {
            if !self.visible.contains(&name) {
                continue;
            }
            let line = tool.schema["description"]
                .as_str()
                .and_then(|s| s.lines().next())
                .unwrap_or_default();
            let desc = line.find(". ").map_or(line, |i| &line[..=i]);
            groups
                .entry(&tool.toolset)
                .or_default()
                .push((&tool.name, desc))
        }
        let mut rows = vec![];
        let mut total = 0;
        for (set, items) in groups {
            let enabled = self.enabled.contains(set);
            if method == "tools.show" {
                if !enabled {
                    continue;
                }
                total += items.len();
                let tools: Vec<_> = items
                    .iter()
                    .map(|(name, desc)| json!({"name":name,"description":desc}))
                    .collect();
                rows.push(json!({"name":set,"tools":tools}))
            } else {
                let mut row =
                    json!({"name":set,"description":"","tool_count":items.len(),"enabled":enabled});
                if method == "tools.list" {
                    row["tools"] = json!(items.iter().map(|i| i.0).collect::<Vec<_>>())
                }
                rows.push(row)
            }
        }
        if method == "tools.show" {
            json!({"sections":rows,"total":total})
        } else {
            json!({"toolsets":rows})
        }
    }
}
pub(super) fn discovery_method(method: &str) -> bool {
    matches!(
        method,
        "tools.list"
            | "toolsets.list"
            | "tools.show"
            | "commands.catalog"
            | "command.resolve"
            | "complete.slash"
            | "complete.path"
    )
}
impl Handler for Discovery<'_> {
    fn owns(&self, actor: &AuthorityConnection, sid: &str) -> bool {
        self.bound(actor) && !sid.is_empty() && self.session == Some(sid)
    }
    fn accepts(&self, actor: &AuthorityConnection, method: &str) -> bool {
        self.bound(actor) && discovery_method(method)
    }
    fn call(&mut self, actor: &AuthorityConnection, method: &str, p: &Value) -> ControlResult {
        actor.authorize("session:read", p)?;
        if !self.accepts(actor, method)
            || p["session_id"]
                .as_str()
                .is_some_and(|sid| !self.owns(actor, sid))
        {
            return Err(denied());
        }
        match method {
            "command.resolve" => self
                .catalog
                .resolve(p["name"].as_str().ok_or_else(invalid)?)
                .ok_or_else(|| AuthorityRefusal::new("unknown_command")),
            "complete.path" => crate::gateway::session_complete_path::complete_path(
                p["session_id"].as_str().unwrap_or_default(),
                p,
                |_| Ok(self.workspace),
                |root, word| methods_complete::path_completion_items(root, word, &mut self.index),
            )
            .map_err(AuthorityRefusal::new),
            "commands.catalog" => Ok(self.catalog.describe()),
            "complete.slash" => Ok(methods_complete::slash_with_tools(
                self.catalog,
                p["text"].as_str().unwrap_or_default(),
                || {
                    let mut c =
                        crate::hermes_cli::commands_completion::SlashCommandCompleter::default();
                    for (name, tool) in self
                        .registry
                        .get_all_entries(self.session.unwrap_or_default())
                    {
                        if self.visible.contains(&name) {
                            c.tools
                                .insert(tool.toolset.clone(), self.enabled.contains(&tool.toolset));
                        }
                    }
                    c
                },
            )),
            _ => Ok(self.tools(method)),
        }
    }
}
