//! Refresh frozen local settings with a generation-checked commit.
use super::session_policy::{
    decode, ensure_section, present_sections, restore_policy, sanitized, session_pinned,
    PolicyResult,
};
use crate::persistence::{
    authority::runtime::SessionRuntimeRepository,
    core::errors::{AuthorityRefusal, PersistenceError},
};
use serde_json::{json, Value};
use std::collections::{BTreeSet, HashSet};

fn follow(target: &mut Value, live: &Value, key: &str) {
    if let Some(v) = live.get(key) {
        target[key] = v.clone();
    } else if let Some(obj) = target.as_object_mut() {
        obj.remove(key);
    }
}
fn names(v: &Value) -> BTreeSet<String> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect()
}
pub(crate) fn terminal_uses_host_cwd(terminal: &Value) -> bool {
    let backend = terminal["TERMINAL_ENV"]
        .as_str()
        .unwrap_or("local")
        .trim()
        .to_ascii_lowercase();
    let mount = terminal["TERMINAL_DOCKER_MOUNT_CWD_TO_WORKSPACE"]
        .as_str()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    backend == "local"
        || (backend == "docker" && matches!(mount.as_str(), "1" | "yes" | "on" | "true"))
}

pub fn refreshed_policy(
    old: &Value,
    profile: &Value,
    terminal: &Value,
    picked: &HashSet<String>,
    mcp_only: bool,
    selected: &BTreeSet<String>,
    enabled_servers: &BTreeSet<String>,
) -> PolicyResult<Value> {
    apply_sections(
        old,
        profile,
        terminal,
        picked,
        mcp_only,
        selected,
        Some(enabled_servers),
    )
}

fn apply_sections(
    old: &Value,
    profile: &Value,
    terminal: &Value,
    picked: &HashSet<String>,
    mcp_only: bool,
    selected: &BTreeSet<String>,
    servers: Option<&BTreeSet<String>>,
) -> PolicyResult<Value> {
    let mut policy = restore_policy(old)?;
    if policy["ignore_user_config"] == true {
        return Ok(old.clone());
    }
    let live = sanitized(&present_sections(profile));
    let mut config = decode(&policy, "config_json")?;
    let request = decode(&policy, "request_json")?;
    let mut tools = names(&policy["toolsets"]);
    let editor = !policy["editor_mcp_json"].is_null();
    if !mcp_only {
        let mut agent_keys = vec![];
        if request.get("max_turns").is_none() {
            agent_keys.push("max_turns");
            follow(&mut config, &live, "max_turns");
        }
        if !session_pinned(
            &config,
            "reasoning",
            request.get("reasoning").is_some() || picked.contains("reasoning"),
        ) {
            agent_keys.extend(["reasoning_effort", "reasoning_overrides"]);
        }
        if request.get("toolsets").is_none() && !editor {
            agent_keys.push("disabled_toolsets");
            follow(&mut config, &live, "platform_toolsets");
            tools = selected.clone();
        }
        if config.get("agent").is_some()
            || agent_keys
                .iter()
                .any(|key| live["agent"].get(*key).is_some())
        {
            let agent = ensure_section(&mut config, "agent")?;
            for k in agent_keys {
                follow(agent, &live["agent"], k);
            }
        }
        follow(&mut config, &live, "checkpoints");
        if request["checkpoints"] == true {
            if !config["checkpoints"].is_object() {
                config["checkpoints"] = json!({});
            }
            config["checkpoints"]["enabled"] = json!(true);
        }
        let mut term = sanitized(terminal);
        if !term.is_object() {
            return Err("invalid_params");
        }
        if request["cwd_explicit"] == true
            || picked.contains("workspace")
            || terminal_uses_host_cwd(&term)
        {
            term["TERMINAL_CWD"] = policy["cwd"].clone();
        }
        policy["terminal_json"] = json!(term.to_string());
    }
    if let Some(enabled_servers) = servers.filter(|_| !editor) {
        let mut known = BTreeSet::new();
        for servers in [&config["mcp_servers"], &live["mcp_servers"]] {
            if let Some(m) = servers.as_object() {
                known.extend(m.keys().cloned());
            }
        }
        let mut requested = BTreeSet::new();
        for name in names(&request["toolsets"]) {
            let key = server_name(&known, &name);
            if known.contains(key) {
                requested.insert(key.to_string());
            }
        }
        follow(&mut config, &live, "mcp_servers");
        for name in &requested {
            if live["mcp_servers"].get(name.as_str()).is_none() {
                ensure_section(&mut config, "mcp_servers")?[name.as_str()] =
                    json!({"enabled":false});
            }
        }
        tools.retain(|name| {
            !known.contains(name) && !name.strip_prefix("mcp-").is_some_and(|s| known.contains(s))
        });
        if !names(&request["toolsets"]).contains("no_mcp") {
            for item in selected {
                let name = server_name(&known, item);
                if enabled_servers.contains(name)
                    && (requested.is_empty() || requested.contains(name))
                    && live["mcp_servers"].get(name).is_some()
                {
                    tools.insert(name.to_owned());
                }
            }
        }
    }
    policy["config_json"] = json!(config.to_string());
    policy["toolsets"] = json!(tools);
    if config == decode(old, "config_json")?
        && decode(&policy, "terminal_json")? == decode(old, "terminal_json")?
        && policy["toolsets"] == old["toolsets"]
    {
        return Ok(old.clone());
    }
    Ok(policy)
}
pub fn commit_refresh(
    store: &dyn SessionRuntimeRepository,
    epoch: i64,
    sid: &str,
    generation: i64,
    old: &Value,
    refresh: impl FnOnce(&HashSet<String>) -> PolicyResult<Value>,
    publish: impl FnOnce(i64, &Value),
) -> Result<Option<i64>, PersistenceError> {
    let picked = store.policy_picks(sid)?;
    let new = refresh(&picked).map_err(AuthorityRefusal::new)?;
    if new == *old {
        return Ok(None);
    }
    let invalid = || AuthorityRefusal::new("invalid_params");
    let mut validated = restore_policy(&new).map_err(AuthorityRefusal::new)?;
    for key in ["credential_ref", "config_secret_ref"] {
        if let Some(v) = new.get(key) {
            validated[key] = v.clone();
        }
    }
    let next = store.commit_refreshed_policy(
        epoch,
        sid,
        old.as_object().ok_or_else(invalid)?,
        validated.as_object().ok_or_else(invalid)?,
        generation,
    )?;
    publish(next, &validated);
    Ok(Some(next))
}

crate::hermes_cli::config::readers! {
    Config {
        agent,
        checkpoints,
        mcp_servers,
    }
}

crate::native::inputs::fields! {
    Request {
        checkpoints,
        cwd_explicit,
        toolsets,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Config {
        agent || {},
    }
}

crate::native::inputs::required! {
    Config {
        mcp_servers,
    }
    Live {
        mcp_servers,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Config {
        agent ["agent"],
    }
    Live {
        mcp_servers ["mcp_servers"],
    }
    Picked {
        reasoning ["reasoning"],
        workspace ["workspace"],
    }
    Request {
        max_turns ["max_turns"],
        reasoning ["reasoning"],
        toolsets ["toolsets"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Config {
        checkpoints,
        mcp_servers,
    }
    Live {
        agent || {},
        mcp_servers,
    }
}

crate::native::inputs::edits! {
    Config {
        pop_mcp_servers remove ["mcp_servers"] => null,
    }
}

crate::native::inputs::assign! {
    Config {
        set_agent ["agent"],
        set_checkpoints ["checkpoints"],
        set_mcp_servers ["mcp_servers"],
    }
    Terminal {
        set_terminal_cwd ["TERMINAL_CWD"],
    }
}

crate::native::inputs::checks! {
    Request {
        checkpoints_is_true ["checkpoints"] eq => true,
        cwd_explicit_is_true ["cwd_explicit"] eq => true,
    }
}

use super::{
    session_controls::{denied, invalid, AuthorityConnection, ControlResult},
    session_local_migration::{adopt_bot_policy, BotChat},
    session_mutations::{mutation_error, PolicyReferences},
};
use crate::persistence::authority::runtime::{PickScope, RefreshRuntime};
use std::collections::HashMap;

fn server_name<'a>(known: &BTreeSet<String>, name: &'a str) -> &'a str {
    if known.contains(name) {
        name
    } else {
        name.strip_prefix("mcp-").unwrap_or(name)
    }
}

/// Drop removed servers from an explicit launch selection before resolving the
/// remaining tools. Keep the original request for future re-enablement.
pub fn refresh_request(old: &Value, live: &Value) -> PolicyResult<Value> {
    let mut request = decode(old, "request_json")?;
    let cfg = decode(old, "config_json")?;
    let mut known = BTreeSet::new();
    for section in [&cfg["mcp_servers"], &live["mcp_servers"]] {
        if let Some(m) = section.as_object() {
            known.extend(m.keys().cloned())
        }
    }
    let enabled = crate::tools::toolsets::enabled_mcp_server_names(live);
    if let Some(tools) = request.get_mut("toolsets") {
        tools
            .as_array_mut()
            .ok_or("invalid_params")?
            .retain(|item| {
                let Some(s) = item.as_str() else { return true };
                let key = server_name(&known, s);
                !known.contains(key) || enabled.contains(key)
            });
    }
    Ok(request)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RefreshMode {
    Resume,
    Mcp,
    Adopt,
}
#[derive(Default, Clone, Copy, Debug)]
pub struct Replaced {
    pub terminal: bool,
    pub servers: bool,
    pub follows: bool,
}

/// Implementations supply public config snapshots. Credentials are rebound in
/// the owner's private store and only opaque references enter the policy.
pub trait RefreshOwner {
    fn authorize_refresh(&self, actor: &AuthorityConnection, sid: &str) -> ControlResult<()>;
    fn profile_snapshot(&self) -> ControlResult<Value>;
    fn terminal_snapshot(&self) -> ControlResult<Value>;
    fn bot_chat(&self, _sid: &str, _profile: &Value) -> ControlResult<BotChat> {
        Ok(BotChat::default())
    }
    fn select_tools(
        &self,
        policy: &Value,
        request: &Value,
        profile: &Value,
    ) -> ControlResult<BTreeSet<String>>;
    fn private_changed(&self, sid: &str, old: &Value, replaced: Replaced) -> ControlResult<bool>;
    fn bind_refresh(
        &mut self,
        sid: &str,
        old: &Value,
        new: &Value,
        replaced: Replaced,
    ) -> ControlResult<PolicyReferences>;
    fn finish_refresh(&mut self, sid: &str, committed: bool);
    fn drop_session_terminal(&mut self, sid: &str) -> ControlResult<()>;
    fn publish_refresh(&mut self, sid: &str, generation: i64, policy: &Value) -> ControlResult<()>;
    fn schedule_refresh(&mut self, sid: &str);
    fn refresh_info(&mut self, sid: &str);
    fn refresh_warning(&mut self, _sid: &str, _reason: &str) {}
}

#[derive(Hash, PartialEq, Eq, Clone)]
struct Key {
    epoch: i64,
    profile: String,
    principal: String,
    sid: String,
}
impl Key {
    fn scope(&self) -> PickScope<'_> {
        PickScope {
            epoch: self.epoch,
            profile: &self.profile,
            principal: &self.principal,
            sid: &self.sid,
        }
    }
}
/// One coordinator per serialized owner loop. Publication is retried before
/// reading another profile snapshot, even on an already attached connection.
#[derive(Default)]
pub struct Refreshes {
    adoptions: HashSet<Key>,
    pending: HashMap<Key, (i64, bool)>,
}
pub struct RefreshSession<'a, R, H> {
    pub store: &'a R,
    pub epoch: i64,
    pub profile: &'a str,
    pub actor: &'a AuthorityConnection,
    pub host: &'a mut H,
    pub refreshes: &'a mut Refreshes,
}
impl<R: RefreshRuntime, H: RefreshOwner> RefreshSession<'_, R, H> {
    fn key(&self, sid: &str) -> ControlResult<Key> {
        if self.profile != self.actor.profile() {
            return Err(denied());
        }
        self.actor
            .authorize("session:read", &json!({"session_id":sid}))?;
        self.host.authorize_refresh(self.actor, sid)?;
        Ok(Key {
            epoch: self.epoch,
            profile: self.profile.into(),
            principal: self.actor.subject().into(),
            sid: sid.into(),
        })
    }
    fn publish(&mut self, key: &Key) -> ControlResult<()> {
        let Some(&(generation, moved)) = self.refreshes.pending.get(key) else {
            return Ok(());
        };
        let sid = &key.sid;
        let state = self.store.pick_state(key.scope()).map_err(mutation_error)?;
        if state.generation == generation {
            if moved {
                if let Err(e) = self.host.drop_session_terminal(sid) {
                    self.host.refresh_warning(sid, &e.reason)
                }
                self.refreshes
                    .pending
                    .insert(key.clone(), (generation, false));
            }
            self.host.publish_refresh(sid, generation, &state.policy)?;
            self.host.schedule_refresh(sid);
            self.host.refresh_info(sid);
        }
        self.refreshes.pending.remove(key);
        Ok(())
    }
    pub fn resume(&mut self, sid: &str, attached: bool) {
        let mode = if attached {
            RefreshMode::Adopt
        } else {
            RefreshMode::Resume
        };
        if let Err(e) = self.refresh(sid, mode) {
            if !matches!(
                e.reason.as_str(),
                "session_busy" | "unknown_execution" | "revision_conflict"
            ) {
                self.host.refresh_warning(sid, &e.reason)
            }
        }
    }
    pub fn refresh(&mut self, sid: &str, mode: RefreshMode) -> ControlResult<Option<i64>> {
        let key = self.key(sid)?;
        if mode == RefreshMode::Mcp {
            self.actor
                .session(&json!({"session_id":sid}), "session:control")?;
        }
        self.publish(&key)?;
        if mode == RefreshMode::Adopt && !self.refreshes.adoptions.contains(&key) {
            return Ok(None);
        }
        let state = self.store.pick_state(key.scope()).map_err(mutation_error)?;
        let old = &state.policy;
        if old["ignore_user_config"] == true
            || super::session_policy::surface(old["source"].as_str().unwrap_or_default()).is_none()
        {
            return Ok(None);
        }
        let mut next = restore_policy(old).map_err(AuthorityRefusal::new)?;
        let live = self.host.profile_snapshot()?;
        let picked = self.store.policy_picks(sid).map_err(mutation_error)?;
        let mcp = mode == RefreshMode::Mcp;
        if !mcp {
            let adopted = adopt_bot_policy(&next, &live, &picked, self.host.bot_chat(sid, &live)?)
                .map_err(AuthorityRefusal::new)?;
            if adopted != next {
                self.refreshes.adoptions.insert(key.clone());
                next = adopted;
            } else {
                self.refreshes.adoptions.remove(&key);
            }
        }
        let mut replaced = Replaced {
            terminal: mode == RefreshMode::Resume,
            servers: mode != RefreshMode::Adopt && next["editor_mcp_json"].is_null(),
            follows: super::session_policy::follows_profile(&next),
        };
        if mode != RefreshMode::Adopt {
            let terminal = if mcp {
                json!({})
            } else {
                self.host.terminal_snapshot()?
            };
            let request = refresh_request(&next, &live).map_err(AuthorityRefusal::new)?;
            let profile = live;
            let selected = if replaced.servers {
                match self.host.select_tools(&next, &request, &profile) {
                    Ok(v) => v,
                    Err(e)
                        if e.reason == "invalid_params"
                            && (mcp || request.get("toolsets").is_some()) =>
                    {
                        // A removed non-server tool invalidated the launch allowlist.
                        // Retain frozen definitions and their private bindings.
                        replaced.servers = false;
                        names(&next["toolsets"])
                    }
                    Err(e) => return Err(e),
                }
            } else {
                names(&next["toolsets"])
            };
            let enabled = crate::tools::toolsets::enabled_mcp_server_names(&profile);
            next = apply_sections(
                &next,
                &profile,
                &terminal,
                &picked,
                mcp,
                &selected,
                replaced.servers.then_some(&enabled),
            )
            .map_err(AuthorityRefusal::new)?;
        }
        let previous = restore_policy(old).map_err(AuthorityRefusal::new)?;
        if next == previous
            && (mode == RefreshMode::Adopt
                || (!replaced.servers && !replaced.terminal)
                || !self.host.private_changed(sid, old, replaced)?)
        {
            return Ok(None);
        }
        let moved = decode(&previous, "terminal_json").map_err(AuthorityRefusal::new)?
            != decode(&next, "terminal_json").map_err(AuthorityRefusal::new)?;
        let result = (|| {
            let refs = self.host.bind_refresh(sid, old, &next, replaced)?;
            next["credential_ref"] = json!(refs.credential);
            next["config_secret_ref"] = json!(refs.config);
            self.host.authorize_refresh(self.actor, sid)?;
            self.store
                .commit_refresh_scoped(key.scope(), &state, next.as_object().ok_or_else(invalid)?)
                .map_err(mutation_error)
        })();
        self.host.finish_refresh(sid, result.is_ok());
        let generation = result?;
        if !mcp {
            self.refreshes.adoptions.remove(&key);
        }
        self.refreshes
            .pending
            .insert(key.clone(), (generation, moved));
        self.publish(&key)?;
        Ok(Some(generation))
    }
}
