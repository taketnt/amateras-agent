use super::{client::*, fixture::*, policy::*};
pub use amateras_agent::{
    gateway::{
        session_ancillary::{McpOutcome, ReloadOwner},
        session_config::mcp_revision,
        session_local_migration::BotChat,
        session_policy_refresh::{RefreshMode, RefreshOwner, RefreshSession, Refreshes, Replaced},
    },
    tui_gateway::method_ctx::WithRefresh,
};
use std::{cell::Cell, collections::BTreeSet};
#[derive(Default)]
pub struct Driver {
    pub events: Vec<String>,
    pub live: Value,
    pub terminal: Value,
    pub fail: &'static str,
    pub bot: BotChat,
    pub changed: bool,
    pub picked: BTreeSet<String>,
    pub reads: Cell<usize>,
    pub checks: Cell<usize>,
    pub published: Value,
    pub generation: i64,
    pub during: Option<Box<dyn Fn()>>,
    pub outcome: McpOutcome,
    pub prompted: bool,
    pub replaced: Option<Replaced>,
}
pub fn driver() -> Driver {
    Driver {
        live: json!({"max_turns":12,"agent":{"reasoning_effort":"high"},"model":{"default":"ignored"},"mcp_servers":{"alpha":{"command":"demo","env":{"private":"hidden"}},"parked":{"enabled":false}}}),
        terminal: json!({"TERMINAL_ENV":"local","token":"hidden"}),
        picked: ["alpha".into(), "file".into()].into(),
        ..Default::default()
    }
}
impl Driver {
    pub fn times(&self, event: &str) -> usize {
        self.events.iter().filter(|v| *v == event).count()
    }
    fn step(&mut self, name: &str) -> ControlResult<()> {
        self.events.push(name.into());
        if self.fail == name {
            return Err(AuthorityRefusal::new("failed"));
        }
        Ok(())
    }
}
impl Handler for Driver {
    fn owns(&self, _: &AuthorityConnection, sid: &str) -> bool {
        sid == root() && self.fail != "owner"
    }
    fn call(&mut self, a: &AuthorityConnection, m: &str, p: &Value) -> ControlResult {
        self.events.push(m.into());
        let mut v = Host::default().call(a, m, p)?;
        v["execution_generation"] = json!(self.generation);
        Ok(v)
    }
}
impl RefreshOwner for Driver {
    fn authorize_refresh(&self, a: &AuthorityConnection, sid: &str) -> ControlResult<()> {
        self.checks.set(self.checks.get() + 1);
        if !self.owns(a, sid)
            || self.fail == "deny"
            || self.fail == "second" && self.checks.get() == 2
        {
            return Err(AuthorityRefusal::new("permission_denied"));
        }
        Ok(())
    }
    fn profile_snapshot(&self) -> ControlResult<Value> {
        self.reads.set(self.reads.get() + 1);
        if self.fail == "read" {
            return Err(AuthorityRefusal::new("unreadable"));
        }
        Ok(self.live.clone())
    }
    fn terminal_snapshot(&self) -> ControlResult<Value> {
        if self.fail == "terminal" {
            return Err(AuthorityRefusal::new("unreadable"));
        }
        Ok(self.terminal.clone())
    }
    fn bot_chat(&self, _: &str, _: &Value) -> ControlResult<BotChat> {
        Ok(self.bot)
    }
    fn select_tools(&self, _: &Value, _: &Value, _: &Value) -> ControlResult<BTreeSet<String>> {
        if self.fail == "selection" {
            return Err(AuthorityRefusal::new("invalid_params"));
        }
        Ok(self.picked.clone())
    }
    fn private_changed(&self, _: &str, _: &Value, _: Replaced) -> ControlResult<bool> {
        Ok(self.changed)
    }
    fn bind_refresh(
        &mut self,
        _: &str,
        _: &Value,
        new: &Value,
        scope: Replaced,
    ) -> ControlResult<PolicyReferences> {
        self.step("bind")?;
        self.replaced = Some(scope);
        assert!(!new.to_string().contains("hidden"));
        if let Some(f) = &self.during {
            f()
        }
        Ok(PolicyReferences {
            credential: Some("ref".into()),
            config: Some("scoped".into()),
        })
    }
    fn finish_refresh(&mut self, _: &str, commit: bool) {
        self.events
            .push(if commit { "commit" } else { "release" }.into())
    }
    fn drop_session_terminal(&mut self, _: &str) -> ControlResult<()> {
        self.step("drop")
    }
    fn publish_refresh(&mut self, _: &str, g: i64, p: &Value) -> ControlResult<()> {
        self.step("publish")?;
        self.generation = g;
        self.published = p.clone();
        Ok(())
    }
    fn schedule_refresh(&mut self, _: &str) {
        self.events.push("schedule".into())
    }
    fn refresh_info(&mut self, _: &str) {
        self.events.push("info".into())
    }
    fn refresh_warning(&mut self, _: &str, reason: &str) {
        self.events.push(format!("warning-{reason}"))
    }
}
impl ReloadOwner for Driver {
    fn approval_config(&self, p: &str) -> ControlResult<Value> {
        assert_eq!(p, "work");
        Ok(json!({"approvals":{"mcp_reload_confirm":self.prompted}}))
    }
    fn save_reload_preference(&mut self, p: &str, key: &str, v: bool) -> bool {
        assert_eq!((p, key, v), ("work", "approvals.mcp_reload_confirm", false));
        self.step("save").is_ok()
    }
    fn reconcile_mcp(&mut self, p: &str, manual: bool) -> ControlResult<McpOutcome> {
        assert_eq!(p, "work");
        self.step(if manual { "manual" } else { "watch" })?;
        Ok(self.outcome.clone())
    }
    fn refresh_cached_agents(&mut self, p: &str) {
        assert_eq!(p, "work");
        self.events.push("cache".into())
    }
}
pub fn refresh_once(
    repo: &SQLiteSessionRuntimeRepository,
    h: &mut Driver,
    owner: &mut Refreshes,
    mode: RefreshMode,
) -> ControlResult<Option<i64>> {
    RefreshSession {
        actor: &actor(&["read", "control"]),
        store: repo,
        epoch: 4,
        profile: "work",
        host: h,
        refreshes: owner,
    }
    .refresh(&root(), mode)
}
