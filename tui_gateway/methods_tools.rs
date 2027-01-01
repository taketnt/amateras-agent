//! Session-specific discovery. Listing tools must not probe providers, evaluate
//! schema callbacks, or register commands on behalf of a client.
use super::{command_discovery::Catalog, method_ctx::Handler, methods_complete};
use crate::gateway::session_ancillary::SessionTools;
use crate::tools::toolsets::{InventoryRow, Toolsets};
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
    live_tools: Option<SessionTools<'a>>,
    skills: Option<(&'a mut LiveSkills, &'a mut dyn SkillOwner)>,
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
            live_tools: None,
            skills: None,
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
    /// Use the same published selection for inventory, slash completion and
    /// tools.show. The visibility ceiling also covers disabled toolsets.
    pub fn with_session_tools(mut self, tools: SessionTools<'a>) -> ControlResult<Self> {
        if self.profile != tools.scope.profile
            || self.subject != tools.scope.subject
            || self.session != Some(tools.scope.session.as_str())
            || !std::ptr::eq(self.registry, tools.registry)
        {
            return Err(denied());
        }
        self.live_tools = Some(tools);
        Ok(self)
    }
    fn inventory(&self, live: &SessionTools<'_>) -> BTreeMap<String, InventoryRow> {
        Toolsets::inventory(
            self.registry,
            &live.scope.registry_key,
            &live.scope.platform,
            self.visible,
            &live.selection.toolsets,
        )
    }
    pub(super) fn live_listing(
        &self,
        a: &AuthorityConnection,
        method: &str,
        p: &Value,
        owner: impl Fn() -> ControlResult<()>,
    ) -> Option<ControlResult> {
        let live = self.live_tools.as_ref()?;
        if !matches!(method, "tools.show" | "tools.list" | "toolsets.list") {
            return None;
        }
        Some((|| {
            crate::gateway::session_controls::fields(p, &["session_id", "profile"])?;
            a.authorize("session:read", p)?;
            let bound = json!({"session_id":live.scope.session});
            let params = if p.get("session_id").is_some() {
                p
            } else {
                &bound
            };
            live.read(a, params, owner, || {
                if method == "tools.show" {
                    return live.sections(Some(self.visible));
                }
                let rows: Vec<_> = self
                    .inventory(live)
                    .into_iter()
                    .map(|(name, group)| {
                        let mut row = json!({"name":name,"description":group.description,
                        "tool_count":group.tools.len(),"enabled":group.enabled});
                        if method == "tools.list" {
                            row["tools"] = json!(group.tools)
                        }
                        row
                    })
                    .collect();
                json!({"toolsets":rows})
            })
        })())
    }

    pub(super) fn live_completion(
        &self,
        a: &AuthorityConnection,
        method: &str,
        p: &Value,
        owner: impl Fn() -> ControlResult<()>,
    ) -> Option<ControlResult> {
        let live = self.live_tools.as_ref()?;
        if method != "complete.slash" {
            return None;
        }
        let text = p["text"].as_str()?;
        if text.len() > 8192 {
            return None;
        }
        let entry = self.catalog.find(text.split_whitespace().next()?)?;
        if entry.name != "/tools" || entry.skill.is_some() {
            return None;
        }
        Some((|| {
            a.authorize("session:read", p)?;
            let bound = json!({"session_id":live.scope.session});
            let params = if p.get("session_id").is_some() {
                p
            } else {
                &bound
            };
            live.read(a, params, owner, || {
                methods_complete::slash_with_tools(self.catalog, text, || {
                    let mut c =
                        crate::hermes_cli::commands_completion::SlashCommandCompleter::default();
                    for row in self.inventory(live).into_values() {
                        if let Some(server) = row.canonical.strip_prefix("mcp-") {
                            if !server.is_empty() {
                                c.mcp_servers.insert(server.into());
                            }
                        } else {
                            c.tools.insert(row.canonical, row.enabled);
                        }
                    }
                    c
                })
            })
        })())
    }

    pub fn with_skills(
        mut self,
        live: &'a mut LiveSkills,
        owner: &'a mut dyn SkillOwner,
    ) -> ControlResult<Self> {
        if self.profile != live.scope.profile
            || self.subject != live.scope.subject
            || self.session != Some(live.scope.session.as_str())
        {
            return Err(denied());
        }
        self.skills = Some((live, owner));
        Ok(self)
    }
    pub(super) fn rescan(
        &mut self,
        a: &AuthorityConnection,
        p: &Value,
        check: impl Fn() -> ControlResult<()>,
    ) -> ControlResult {
        crate::gateway::session_ancillary::reload_skills(a, p, |sid| {
            if !self.owns(a, sid) {
                return Err(denied());
            }
            check()?;
            let (live, owner) = self
                .skills
                .as_mut()
                .ok_or_else(|| AuthorityRefusal::new("unknown_method"))?;
            live.reload(a, *owner, check)
        })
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
        let entries = self
            .registry
            .get_all_entries(self.session.unwrap_or_default());
        let visible = entries
            .into_iter()
            .filter(|(name, _)| self.visible.contains(name));
        if method == "tools.show" {
            return crate::gateway::session_ancillary::tool_sections(
                visible
                    .filter(|(_, tool)| self.enabled.contains(&tool.toolset))
                    .map(|(_, tool)| {
                        (
                            tool.toolset.as_str(),
                            tool.name.as_str(),
                            tool.schema["description"].as_str().unwrap_or_default(),
                        )
                    }),
            );
        }
        let mut groups: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for (_, tool) in visible {
            groups.entry(&tool.toolset).or_default().push(&tool.name)
        }
        let rows:Vec<_>=groups.into_iter().map(|(set,items)|{
            let mut row=json!({"name":set,"description":"","tool_count":items.len(),"enabled":self.enabled.contains(set)});
            if method=="tools.list"{row["tools"]=json!(items)}
            row
        }).collect();
        json!({"toolsets":rows})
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
    fn toolset_list(
        &self,
        a: &AuthorityConnection,
        method: &str,
        p: &Value,
    ) -> Option<ControlResult> {
        self.live_listing(a, method, p, || Ok(()))
    }
    fn session_tools(&self, a: &AuthorityConnection, p: &Value) -> Option<ControlResult> {
        if let Some(r) = self.live_listing(a, "tools.show", p, || Ok(())) {
            return Some(r);
        }
        Some((|| {
            crate::gateway::session_controls::fields(p, &["session_id", "profile"])?;
            let sid = a.session(p, "session:read")?;
            self.owner(a, sid)?;
            Ok(self.tools("tools.show"))
        })())
    }
    fn reload_skills(&mut self, a: &AuthorityConnection, p: &Value) -> ControlResult {
        self.rescan(a, p, || Ok(()))
    }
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
        if let Some(r) = self.live_listing(actor, method, p, || Ok(())) {
            return r;
        }
        if let Some(r) = self.live_completion(actor, method, p, || Ok(())) {
            return r;
        }
        let catalog = match (&self.skills, method) {
            (Some((live, owner)), "commands.catalog" | "complete.slash" | "command.resolve") => {
                live.check(actor, *owner)?;
                &live.catalog
            }
            _ => self.catalog,
        };
        match method {
            "command.resolve" => catalog
                .resolve(p["name"].as_str().ok_or_else(invalid)?)
                .ok_or_else(|| AuthorityRefusal::new("unknown_command")),
            "complete.path" => crate::gateway::session_complete_path::complete_path(
                p["session_id"].as_str().unwrap_or_default(),
                p,
                |_| Ok(self.workspace),
                |root, word| methods_complete::path_completion_items(root, word, &mut self.index),
            )
            .map_err(AuthorityRefusal::new),
            "commands.catalog" => Ok(catalog.describe()),
            "complete.slash" => Ok(methods_complete::slash_with_tools(
                catalog,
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

use crate::agent::skill_commands::{diff_command_snapshots, Invocation, SkillIndex, SkillInputs};

/// All identity fields originate in the session owner. The generation must
/// change when the project, profile or skill access policy changes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SkillScope {
    pub subject: String,
    pub profile: String,
    pub session: String,
    pub generation: u64,
    pub platform: String,
    pub project: Option<std::path::PathBuf>,
}
pub trait SkillOwner {
    fn current(&self, scope: &SkillScope) -> bool;
    /// Return freshly authorized directories and enabled plugins without
    /// consulting a previous command scan.
    fn inputs(&mut self, scope: &SkillScope) -> ControlResult<SkillInputs>;
    fn usage(&self, _scope: &SkillScope, _name: &str) -> u64 {
        0
    }
    fn origin(&self, _scope: &SkillScope, _name: &str) -> Option<String> {
        None
    }
}
pub struct LiveSkills {
    scope: SkillScope,
    catalog: Catalog,
    index: SkillIndex,
    revision: u64,
}
impl LiveSkills {
    /// Seed with the last displayed command catalog for this scope, or a
    /// built-in catalog on first use. Only scanned targets are invocable.
    pub fn new(scope: SkillScope, catalog: Catalog) -> ControlResult<Self> {
        if [
            &scope.session,
            &scope.profile,
            &scope.subject,
            &scope.platform,
        ]
        .iter()
        .any(|s| s.trim().is_empty())
            || scope.project.as_ref().is_some_and(|p| !p.is_absolute())
        {
            return Err(invalid());
        }
        Ok(Self {
            scope,
            catalog,
            index: SkillIndex::default(),
            revision: 0,
        })
    }
    pub fn revision(&self) -> u64 {
        self.revision
    }
    fn check(&self, a: &AuthorityConnection, owner: &dyn SkillOwner) -> ControlResult<()> {
        let s = &self.scope;
        if a.profile() != s.profile || a.subject() != s.subject {
            return Err(denied());
        }
        a.session(&json!({"session_id":s.session}), "session:read")?;
        if !owner.current(s) {
            return Err(AuthorityRefusal::new("stale_generation"));
        }
        Ok(())
    }
    pub fn invoke(
        &self,
        a: &AuthorityConnection,
        owner: &dyn SkillOwner,
        line: &str,
    ) -> ControlResult<Option<Invocation>> {
        self.check(a, owner)?;
        a.authorize("session:submit", &json!({}))?;
        let result = self.index.invoke(line, Some(&self.scope.session));
        self.check(a, owner)?;
        Ok(result)
    }
    fn reload(
        &mut self,
        a: &AuthorityConnection,
        owner: &mut dyn SkillOwner,
        check: impl Fn() -> ControlResult<()>,
    ) -> ControlResult {
        self.check(a, owner)?;
        let mut inputs = owner.inputs(&self.scope)?;
        if inputs.roots.cwd != self.scope.project
            || inputs
                .availability
                .platform
                .as_ref()
                .is_some_and(|v| v != &self.scope.platform)
        {
            return Err(denied());
        }
        inputs.availability.platform = Some(self.scope.platform.clone());
        let mut next = self.catalog.without_skills();
        inputs
            .reserved
            .extend(next.canonical.keys().map(|k| k[1..].to_owned()));
        let index = SkillIndex::scan(&inputs).map_err(|e| match e.kind() {
            std::io::ErrorKind::PermissionDenied => denied(),
            _ => AuthorityRefusal::new("storage_unavailable"),
        })?;
        for (name, desc, plugin) in index.entries() {
            let origin = owner.origin(&self.scope, name).unwrap_or_else(|| {
                if plugin {
                    "plugin".into()
                } else {
                    "local".into()
                }
            });
            if !next.skill(name, desc, owner.usage(&self.scope, name), &origin) {
                return Err(invalid());
            }
        }
        let snapshot = index.snapshot();
        let mut diff = diff_command_snapshots(&self.catalog.skill_snapshot(), &snapshot);
        diff["commands"] = json!(snapshot.len());
        let revision = self.revision.checked_add(1).ok_or_else(invalid)?;
        // A scan may span a revocation or a workspace change. Publish only
        // after the host and stream both still vouch for this session.
        check()?;
        self.check(a, owner)?;
        self.catalog = next;
        self.index = index;
        self.revision = revision;
        Ok(diff)
    }
}

use crate::hermes_cli::{
    config_backend::{parse, read_versioned},
    config_store::ConfigStore,
    tools_config::{Catalog as ConfigCatalog, EditError, ToolEdit},
};

/// Implement on the serialized profile/session owner. Keep the lease until
/// committed returns. A running or queued turn must refuse the reset.
pub trait ToolChangeOwner {
    /// Verify write access and return the current idle generation.
    fn idle_generation(&self, a: &AuthorityConnection, session: Option<&str>)
        -> ControlResult<u64>;
    /// Authorize exactly these profile leaves and the requested session reset.
    fn approve(
        &mut self,
        a: &AuthorityConnection,
        session: Option<&str>,
        edit: &ToolEdit,
    ) -> ControlResult<()>;
    /// Invalidate the published selection and reset only the named session.
    /// The file is already committed. Profile-only edits have no session reset.
    fn committed(&mut self, session: Option<&str>, edit: &ToolEdit);
}

pub struct ToolSettings<'a, O> {
    pub profile: &'a str,
    pub subject: &'a str,
    pub home: &'a std::path::Path,
    pub catalog: ConfigCatalog<'a>,
    pub plugin_servers: &'a Names,
    pub locked: &'a [&'a str],
    pub owner: &'a mut O,
}
fn storage_error(reason: String) -> AuthorityRefusal {
    AuthorityRefusal::new(match reason.as_str() {
        "configuration version conflict" | "config changed while editing" => "revision_conflict",
        _ => "storage_unavailable",
    })
}
impl<O: ToolChangeOwner> ToolSettings<'_, O> {
    pub fn configure(
        &mut self,
        a: &AuthorityConnection,
        p: &Value,
        host: &impl Handler,
    ) -> ControlResult {
        use crate::gateway::session_controls::fields;
        a.authorize("session:read", p)?;
        a.authorize("session:control", p)?;
        fields(p, &["action", "names", "session_id", "profile"])?;
        if a.subject() != self.subject
            || a.profile() != self.profile
            || !self.home.is_absolute()
            || self.home.is_symlink()
        {
            return Err(denied());
        }
        let session = match p.get("session_id") {
            None => None,
            Some(_) => Some(a.session(p, "session:control")?),
        };
        let enable = match p["action"].as_str() {
            Some("enable") => true,
            Some("disable") => false,
            _ => return Err(invalid()),
        };
        let targets: Vec<_> = p["names"]
            .as_array()
            .ok_or_else(invalid)?
            .iter()
            .map(|v| v.as_str().map(str::to_owned).ok_or_else(invalid))
            .collect::<ControlResult<_>>()?;
        if targets.iter().all(|t| t.trim().is_empty()) {
            return Err(invalid());
        }
        let check = |owner: &O| {
            if let Some(sid) = session {
                host.owner(a, sid)?
            }
            owner.idle_generation(a, session)
        };
        let generation = check(self.owner)?;
        let (source, version) = read_versioned(self.home).map_err(storage_error)?;
        let raw = parse(&source).map_err(storage_error)?;
        let edit = self
            .catalog
            .plan_cli(&raw, &targets, enable, self.plugin_servers, self.locked)
            .map_err(|e| match e {
                EditError::PluginServer | EditError::Locked => denied(),
                EditError::InvalidTargets => invalid(),
                EditError::InvalidConfiguration => AuthorityRefusal::new("invalid_configuration"),
            })?;
        self.owner.approve(a, session, &edit)?;
        if check(self.owner)? != generation {
            return Err(AuthorityRefusal::new("stale_generation"));
        }
        // patch_keys compares the original version and rechecks managed paths
        // under the profile lock, including when the requested value is current.
        ConfigStore::for_home(self.home)
            .patch_keys(&edit.patch, version, self.locked)
            .map_err(storage_error)?;
        self.owner.committed(session, &edit);
        Ok(
            json!({"changed":edit.changed,"unknown":edit.unknown,"missing_servers":edit.missing_servers,
            "enabled_toolsets":edit.enabled_toolsets,"reset":session.is_some(),"info":null}),
        )
    }
}

pub struct WithToolSettings<'a, H, O> {
    pub host: &'a mut H,
    pub settings: ToolSettings<'a, O>,
}
impl<H: Handler, O: ToolChangeOwner> Handler for WithToolSettings<'_, H, O> {
    super::method_ctx::mounted!(host);
    fn configure_tools(&mut self, a: &AuthorityConnection, p: &Value) -> ControlResult {
        self.settings.configure(a, p, self.host)
    }
}

use super::{
    methods_plugin_catalog::PublishedCatalog, methods_tools_plugin_servers::Registrations,
};
use crate::hermes_cli::{
    plugin_catalog::{adopted, exact_sha},
    plugin_catalog_presence,
    plugin_identity::keyed_identity,
    plugins_cmd::matches_bundled_default_on_kinds,
    plugins_cmd_catalog::same_source_catalog,
    plugins_cmd_listing::Selection,
    plugins_settings::fields::plugin_settings_fields,
};

/// All maps use canonical loader keys, including when two categories share a leaf name.
#[derive(Default)]
pub struct InstalledPlugins {
    pub entries: Vec<Value>,
    pub selection: Selection,
    pub runtime: Registrations,
    pub settings: BTreeMap<String, Value>,
    pub present_secrets: BTreeMap<String, Names>,
    pub installs: BTreeMap<String, Value>,
}

fn field<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or_default()
}

impl InstalledPlugins {
    fn status(&self, entry: &Value, key: &str, keys: &Names) -> &'static str {
        let names = keyed_identity(key, field(entry, "name"), keys);
        if !names.is_disjoint(&self.selection.disabled) || entry["removed"] == true {
            return "disabled";
        }
        let default_on = entry["source"] == "bundled"
            && entry["portable"] != true
            && !field(entry, "install_dir").is_empty()
            && matches_bundled_default_on_kinds(field(&entry["manifest"], "kind"));
        if default_on
            || !names.is_disjoint(&self.selection.enabled)
            || !names.is_disjoint(&self.selection.active)
        {
            "enabled"
        } else {
            "not enabled"
        }
    }
    fn legacy(&self) -> Value {
        let admitted: Names = self
            .entries
            .iter()
            .filter(|e| adopted(field(e, "name")))
            .filter_map(|e| e["key"].as_str().map(String::from))
            .collect();
        let plugins: Vec<_> = self
            .runtime
            .loaded
            .iter()
            .filter(|(key, _)| admitted.contains(*key) || adopted(key))
            .map(|(name, item)| {
                let version = item.version.as_deref().unwrap_or("?");
                json!({"name":name,"version":version,"enabled":!item.disabled})
            })
            .collect();
        json!({"plugins":plugins})
    }
    fn rows(&self, catalog: &PublishedCatalog) -> Value {
        let mut entries: Vec<_> = self
            .entries
            .iter()
            .filter(|e| {
                adopted(field(e, "name"))
                    && matches!(
                        field(e, "source"),
                        "git" | "user" | "project" | "bundled" | "entrypoint"
                    )
            })
            .collect();
        let key = |e: &Value| {
            e["key"]
                .as_str()
                .unwrap_or_else(|| field(e, "name"))
                .to_owned()
        };
        entries.sort_by_key(|e| {
            (
                field(e, "name"),
                field(e, "version"),
                field(e, "description"),
                field(e, "source"),
                key(e),
            )
        });
        let mut counts = BTreeMap::new();
        for e in &entries {
            *counts.entry(key(e)).or_insert(0) += 1;
        }
        let keys: Names = self.entries.iter().map(key).collect();
        let mut tools = self.runtime.ownership();
        let mut rows = Vec::new();
        let mut bundled = 0;
        for entry in entries {
            let id = key(entry);
            if id.is_empty() || counts[&id] != 1 {
                continue;
            }
            let source = field(entry, "source");
            bundled += usize::from(source == "bundled");
            let dir = field(entry, "install_dir");
            let portable = entry["portable"] == true;
            let manifest = &entry["manifest"];
            let servers = if portable && !dir.is_empty() {
                self.runtime.rows(&id, manifest)
            } else {
                vec![]
            };
            let schema = manifest["config_schema"]
                .as_object()
                .map(|s| {
                    plugin_settings_fields(
                        &id,
                        s,
                        self.settings.get(&id).unwrap_or(&Value::Null),
                        |env| {
                            self.present_secrets
                                .get(&id)
                                .is_some_and(|v| v.contains(env))
                        },
                    )
                })
                .unwrap_or_default();
            let mut row = json!({"name":entry["name"],"key":id,"version":field(entry,"version"),
                "description":field(entry,"description"),"source":source,"status":self.status(entry,&id,&keys),
                "portable":portable,"install_dir":dir,"has_desktop_half":!dir.is_empty() && entry["has_desktop_half"]==true,
                "settings_schema":schema,"servers":servers,"tools":tools.remove(&id).unwrap_or_default(),"catalog_default":false});
            if let Some(install) = self.installs.get(&id).filter(|_| !dir.is_empty()) {
                for (src, dst) in [("sha", "installed_sha"), ("pinned_sha", "pinned_sha")] {
                    if exact_sha(field(install, src)) {
                        row[dst] = install[src].clone();
                    }
                }
                if install["installed_source"].is_string() {
                    row["installed_source"] = install["installed_source"].clone()
                }
                if !field(install, "update_target").is_empty() {
                    row["update_available"] = json!(true);
                    row["update_target"] = install["update_target"].clone();
                }
                let mut matched = catalog.entries().iter().filter(|item| {
                    same_source_catalog(item, install)
                        && (field(install, "catalog_name").is_empty()
                            || item["name"] == install["catalog_name"])
                });
                if let (Some(item), None) = (matched.next(), matched.next()) {
                    for k in ["name", "tier", "sha", "version", "default"] {
                        row[format!("catalog_{k}")] = item[k].clone();
                    }
                }
            }
            rows.push(row)
        }
        json!({"user_count":rows.len()-bundled,"bundled_count":bundled,"plugins":rows})
    }
}

/// One authenticated snapshot. The host invalidates the lease on profile or registry replacement.
pub struct WithPlugins<'a, H> {
    pub host: &'a mut H,
    pub profile: &'a str,
    pub subject: &'a str,
    pub current: &'a dyn Fn() -> bool,
    pub installed: &'a InstalledPlugins,
    pub catalog: plugin_catalog_presence::Catalog<'a>,
    pub removed: &'a [Value],
}
impl<H: Handler> Handler for WithPlugins<'_, H> {
    super::method_ctx::mounted!(host);
    fn plugin_query(&self, a: &AuthorityConnection, m: &str, p: &Value) -> ControlResult {
        use crate::gateway::session_controls::fields;
        a.authorize("session:read", p)?;
        if a.profile() != self.profile || a.subject() != self.subject || !(self.current)() {
            return Err(denied());
        }
        let published = || PublishedCatalog::new(self.catalog.entries, self.removed);
        let value = match m {
            "plugins.list" => {
                fields(p, &[])?;
                self.installed.legacy()
            }
            "plugins.catalog.lookup" => {
                fields(p, &["profile", "name"])?;
                let name = p["name"].as_str().ok_or_else(invalid)?;
                published().lookup(name)
            }
            "plugins.manage" => {
                let action = p
                    .get("action")
                    .map_or(Ok("list"), |v| v.as_str().ok_or_else(invalid))?;
                match action {
                    "list" => {
                        fields(p, &["profile", "action"])?;
                        self.installed.rows(&published())
                    }
                    "onboarding" => {
                        fields(p, &["profile", "action"])?;
                        json!({"onboarding":published().presence(&self.catalog).onboarding_entries()})
                    }
                    "presence" => {
                        fields(p, &["profile", "action", "names"])?;
                        let names = match &p["names"] {
                            Value::Null => vec![],
                            Value::Array(values) => values
                                .iter()
                                .map(|v| v.as_str().ok_or_else(invalid))
                                .collect::<ControlResult<Vec<_>>>()?,
                            _ => return Err(invalid()),
                        };
                        json!({"presence":published().presence(&self.catalog).presence_for(&names)})
                    }
                    _ => return Err(AuthorityRefusal::new("unknown_method")),
                }
            }
            _ => return Err(AuthorityRefusal::new("unknown_method")),
        };
        if !(self.current)() {
            return Err(denied());
        }
        Ok(value)
    }
}
