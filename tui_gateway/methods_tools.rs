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
        a.authorize("session:read", p)?;
        if a.profile() != self.profile || a.subject() != self.subject || !(self.current)() {
            return Err(denied());
        }
        let value = self.installed.query(m, p, &self.catalog, self.removed)?;
        if !(self.current)() {
            return Err(denied());
        }
        Ok(value)
    }
}

impl InstalledPlugins {
    fn query(
        &self,
        m: &str,
        p: &Value,
        catalog: &plugin_catalog_presence::Catalog<'_>,
        removed: &[Value],
    ) -> ControlResult {
        use crate::gateway::session_controls::fields;
        let published = || PublishedCatalog::new(catalog.entries, removed);
        let value = match m {
            "plugins.list" => {
                fields(p, &[])?;
                self.legacy()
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
                        self.rows(&published())
                    }
                    "onboarding" => {
                        fields(p, &["profile", "action"])?;
                        json!({"onboarding":published().presence(catalog).onboarding_entries()})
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
                        json!({"presence":published().presence(catalog).presence_for(&names)})
                    }
                    _ => return Err(AuthorityRefusal::new("unknown_method")),
                }
            }
            _ => return Err(AuthorityRefusal::new("unknown_method")),
        };

        Ok(value)
    }
}

use crate::gateway::session_controls::fields as plugin_fields;
use crate::hermes_cli::{
    config_store::ConfigPatch,
    plugins_admission::{self, AdmissionRefused, Publisher},
    plugins_auto_update::{auto_update_state, clear_check_marker},
    plugins_cmd::find_plugin_entry,
    plugins_cmd_toggle::plan_toggle,
    plugins_settings::fields::settings_patch,
};
use std::path::Path;

/// The profile owner serializes changes until the corresponding callback returns.
/// The publisher checks the selection revision and dependencies under its own lock.
pub trait PluginOwner: Publisher {
    /// Only expose the publisher for the currently leased profile.
    fn maintenance(&mut self) -> Option<&mut dyn PluginMaintenance> {
        None
    }
    fn generation(&self, a: &AuthorityConnection) -> ControlResult<u64>;
    fn approve_patch(&mut self, a: &AuthorityConnection, patch: &ConfigPatch) -> ControlResult<()>;
    /// Return the current selection after checking the install, active profiles
    /// and any explicit force grant. Force only applies to a disable.
    fn approve_toggle(
        &mut self,
        a: &AuthorityConnection,
        key: &str,
        enable: bool,
        force: bool,
    ) -> ControlResult<plugins_admission::Selection>;
    /// Reconcile saved toolsets and report whether the gateway loaded this plugin now.
    fn toggled(&mut self, key: &str, enabled: bool) -> bool;
    /// Queue only the named servers for a launch-input comparison off the RPC thread.
    fn settings_saved(
        &mut self,
        key: &str,
        written: &[String],
        event: Option<&str>,
        servers: &Names,
    );
    fn policy_saved(&mut self, enabled: bool, marker_cleared: bool);
}

pub struct WithPluginPreferences<'a, H, O> {
    pub host: &'a mut H,
    pub owner: &'a mut O,
    pub home: &'a Path,
    pub profile: &'a str,
    pub subject: &'a str,
    pub locked: &'a [&'a str],
    pub installed: &'a mut InstalledPlugins,
    pub catalog: plugin_catalog_presence::Catalog<'a>,
    pub removed: &'a [Value],
}

impl<H, O: PluginOwner> WithPluginPreferences<'_, H, O> {
    fn generation(&self, a: &AuthorityConnection, p: &Value) -> ControlResult<u64> {
        a.authorize("session:read", p)?;
        if a.profile() != self.profile
            || a.subject() != self.subject
            || !self.home.is_absolute()
            || self.home.is_symlink()
        {
            return Err(denied());
        }
        self.owner.generation(a)
    }
    fn recheck(&self, a: &AuthorityConnection, p: &Value, g: u64) -> ControlResult<()> {
        if self.generation(a, p)? != g {
            return Err(AuthorityRefusal::new("stale_generation"));
        }
        Ok(())
    }
    fn row(&self, key: &str) -> Value {
        let catalog = PublishedCatalog::new(self.catalog.entries, self.removed);
        let mut listing = self.installed.rows(&catalog);
        listing["plugins"]
            .as_array_mut()
            .and_then(|rows| rows.iter_mut().find(|r| r["key"] == key))
            .map(Value::take)
            .unwrap_or_default()
    }
    fn toggle(
        &mut self,
        a: &AuthorityConnection,
        p: &Value,
        g: u64,
        entry: &Value,
        key: &str,
    ) -> ControlResult {
        use crate::hermes_cli::plugin_catalog::match_removed;
        plugin_fields(p, &["profile", "action", "key", "name", "enable", "force"])?;
        let enable = p["enable"].as_bool().ok_or_else(invalid)?;
        let force = match &p["force"] {
            Value::Null => false,
            Value::Bool(v) => *v,
            _ => return Err(invalid()),
        };
        if enable && force {
            return Err(invalid());
        }
        let install = self.installed.installs.get(key).unwrap_or(&Value::Null);
        if enable
            && (entry["removed"] == true
                || entry["revoked"] == true
                || !field(entry, "manifest_error").is_empty()
                || [
                    field(entry, "name"),
                    field(install, "catalog_name"),
                    field(install, "repo"),
                ]
                .iter()
                .any(|name| match_removed(name, self.removed).is_some()))
        {
            return Err(denied());
        }
        // Both selection lists are published together. Check the same path
        // policy as file-backed edits before calling the admission owner.
        let selection_paths = ConfigPatch {
            set: ["plugins.enabled", "plugins.disabled"]
                .map(|name| (name.to_string(), json!([])))
                .into(),
            ..Default::default()
        };
        selection_paths
            .apply(&json!({}), self.locked)
            .map_err(|_| denied())?;
        let selection = self.owner.approve_toggle(a, key, enable, force)?;
        if selection.enabled != self.installed.selection.enabled
            || selection.disabled != self.installed.selection.disabled
        {
            return Err(AuthorityRefusal::new("stale_generation"));
        }
        let refuse = |err| match err {
            AdmissionRefused::SelectionRaced(_) => AuthorityRefusal::new("revision_conflict"),
            AdmissionRefused::DependencyConflict { .. } => {
                AuthorityRefusal::new("dependency_conflict")
            }
            AdmissionRefused::Refused(_) => denied(),
        };
        let plan =
            plan_toggle(&self.installed.entries, entry, selection, enable).map_err(refuse)?;
        self.recheck(a, p, g)?;
        let mut reloaded = false;
        if let Some(proposal) = &plan {
            plugins_admission::admit_plugin_set_change(self.owner, self.home, proposal)
                .map_err(refuse)?;
            self.installed
                .selection
                .enabled
                .clone_from(&proposal.enabled);
            self.installed
                .selection
                .disabled
                .clone_from(&proposal.disabled);
            reloaded = self.owner.toggled(key, enable) && enable;
        }
        Ok(
            json!({"ok":true,"name":key,"plugin":self.row(key),"unchanged":plan.is_none(),
            "gateway_reloaded":reloaded,"restart_required":plan.is_some()&&!reloaded,"activation":null}),
        )
    }

    fn save(
        &mut self,
        a: &AuthorityConnection,
        p: &Value,
        g: u64,
        target: Option<(&Value, &str)>,
    ) -> ControlResult {
        let (text, version) = read_versioned(self.home).map_err(storage_error)?;
        let doc = parse(&text).map_err(storage_error)?;
        if doc.get("plugins").is_some_and(|v| !v.is_object()) {
            return Err(invalid());
        }
        let (patch, written) = if let Some((entry, key)) = target {
            plugin_fields(p, &["action", "key", "name", "profile", "values"])?;
            let values = p["values"].as_object().ok_or_else(invalid)?;
            let schema = entry["manifest"]["config_schema"]
                .as_object()
                .ok_or_else(invalid)?;
            settings_patch(&doc, key, schema, values).map_err(|_| invalid())?
        } else {
            plugin_fields(p, &["action", "profile", "enable"])?;
            if p["enable"].is_null() {
                self.recheck(a, p, g)?;
                return Ok(auto_update_state(&doc));
            }
            let enable = p["enable"].as_bool().ok_or_else(invalid)?;
            if doc.get("plugins.auto_apply").is_some() {
                return Err(invalid());
            }
            let mut patch = ConfigPatch::default();
            patch.set.insert("plugins.auto_apply".into(), json!(enable));
            (patch, vec![])
        };
        let updated = patch.apply(&doc, self.locked).map_err(|_| denied())?;
        self.owner.approve_patch(a, &patch)?;
        self.recheck(a, p, g)?;
        ConfigStore::for_home(self.home)
            .patch_keys(&patch, version, self.locked)
            .map_err(storage_error)?;
        let Some((entry, key)) = target else {
            let enabled = p["enable"] == true;
            self.owner
                .policy_saved(enabled, enabled && clear_check_marker(self.home).is_ok());
            return Ok(auto_update_state(&updated));
        };
        self.installed.settings.insert(
            key.into(),
            updated["plugins"]["entries"][key]["settings"].clone(),
        );
        let event =
            crate::hermes_cli::plugin_events::plugin_event_name(key, "settings.changed").ok();
        let servers = self.installed.runtime.restart_candidates(key, entry);
        self.owner
            .settings_saved(key, &written, event.as_deref(), &servers);
        Ok(json!({"ok":true,"name":key,"written":written,"plugin":self.row(key)}))
    }
}
impl<H: Handler, O: PluginOwner> Handler for WithPluginPreferences<'_, H, O> {
    super::method_ctx::mounted!(host);
    fn plugin_query(&self, a: &AuthorityConnection, m: &str, p: &Value) -> ControlResult {
        let g = self.generation(a, p)?;
        let result = self.installed.query(m, p, &self.catalog, self.removed)?;
        self.recheck(a, p, g)?;
        Ok(result)
    }
    fn plugin_preferences(&mut self, a: &AuthorityConnection, p: &Value) -> ControlResult {
        if !matches!(p["action"].as_str(), Some("check" | "inspect"))
            && (p["action"] != "auto_update" || !p["enable"].is_null())
        {
            a.authorize("session:control", p)?;
        }
        let g = self.generation(a, p)?;
        if matches!(
            p["action"].as_str(),
            Some("inspect" | "install" | "install_desktop" | "remove_desktop")
        ) {
            return self.installation(a, p, g);
        }
        if matches!(
            p["action"].as_str(),
            Some("check" | "update" | "update_all" | "remove")
        ) {
            return self.maintain(a, p, g);
        }
        if p["action"] == "auto_update" {
            return self.save(a, p, g, None);
        }
        let id = match &p["key"] {
            Value::Null => p["name"].as_str().ok_or_else(invalid)?,
            Value::String(v) => v,
            _ => return Err(invalid()),
        };
        let entry = find_plugin_entry(&self.installed.entries, &self.installed.installs, id)
            .ok_or_else(invalid)?
            .clone();
        let key = entry["key"]
            .as_str()
            .unwrap_or_else(|| field(&entry, "name"));
        match p["action"].as_str() {
            Some("toggle") => self.toggle(a, p, g, &entry, key),
            Some("settings") => self.save(a, p, g, Some((&entry, key))),
            _ => Err(invalid()),
        }
    }
}

use crate::hermes_cli::{
    plugins_cadence::{cached_git_updates, profile_check_cache},
    plugins_cmd_git::canonical_source,
    plugins_cmd_install::{snapshot_generation, PluginHost},
    plugins_cmd_remove::removal_plan,
    plugins_cmd_update::{review_update, UpdateDecision},
    plugins_cmd_update_all::{candidate_state, plan_update_all, CandidateState},
    plugins_updates::{profile_checks, public_check_results},
};

/// Snapshots and artifacts must be local and scoped to the authenticated owner.
/// The owner lease covers the batch. Each publication still needs its own approval.
pub trait PluginMaintenance: PluginHost {
    /// Replace the last check only if this inventory generation still matches.
    fn record_checks(&mut self, generation: u64, rows: &[Value]) -> ControlResult<()>;
    /// Refresh discovery after a successful atomic publication. Return true
    /// only when the gateway actually reloaded the updated plugin.
    fn refresh(&mut self, proposal: &Value, inventory: &mut InstalledPlugins) -> bool;
}

fn maintenance_error() -> AuthorityRefusal {
    AuthorityRefusal::new("plugin_operation_failed")
}

impl InstalledPlugins {
    fn target_key(&self, name: &str, old: &Value) -> Option<String> {
        let key = old["key"].as_str().unwrap_or(name);
        let entry = find_plugin_entry(&self.entries, &self.installs, key)?;
        if entry["name"] != name
            || entry["key"].as_str().unwrap_or(name) != key
            || !matches!(entry["source"].as_str(), Some("git" | "user"))
        {
            return None;
        }
        Some(key.into())
    }
    fn sync_hints(&mut self, snapshot: &Value, cache: &[Value]) {
        let Some(installs) = snapshot["installed"].as_object() else {
            return;
        };
        let hints = cached_git_updates(cache, installs);
        for row in self.installs.values_mut() {
            if let Some(map) = row.as_object_mut() {
                map.remove("update_target");
            }
        }
        for (name, latest) in hints {
            let old = &installs[&name];
            let Some(key) = self.target_key(&name, old) else {
                continue;
            };
            let Some(record) = self.installs.get_mut(&key) else {
                continue;
            };
            let Ok(source) = canonical_source(field(record, "repo"), record["subdir"].as_str())
            else {
                continue;
            };
            if record["sha"] == old["revision"]
                && old["source"] == source
                && record["pinned_sha"].is_null()
            {
                record["update_target"] = json!(latest)
            }
        }
    }
}
impl<H, O: PluginOwner> WithPluginPreferences<'_, H, O> {
    fn local(&mut self) -> ControlResult<&mut dyn PluginMaintenance> {
        self.owner.maintenance().ok_or_else(denied)
    }
    fn snapshot(&mut self) -> ControlResult {
        let snapshot = self.local()?.snapshot().map_err(|_| maintenance_error())?;
        snapshot_generation(&snapshot).map_err(|_| maintenance_error())?;
        Ok(snapshot)
    }
    fn publish_local(
        &mut self,
        a: &AuthorityConnection,
        p: &Value,
        g: u64,
        snapshot: &Value,
        proposal: &Value,
    ) -> ControlResult<bool> {
        self.recheck(a, p, g)?;
        if !self.local()?.authorize(proposal) {
            return Err(denied());
        }
        // Approval can take arbitrarily long. Do not transfer approval to a
        // different tree, even when its human-readable revision stayed the same.
        if self.snapshot()? != *snapshot {
            return Err(AuthorityRefusal::new("revision_conflict"));
        }
        self.recheck(a, p, g)?;
        let local = self.owner.maintenance().ok_or_else(denied)?;
        local
            .publish_explicit(proposal)
            .map_err(|_| maintenance_error())?;
        Ok(local.refresh(proposal, self.installed))
    }

    fn maintain(&mut self, a: &AuthorityConnection, p: &Value, g: u64) -> ControlResult {
        let action = field(p, "action");
        match action {
            "update" => plugin_fields(
                p,
                &["action", "profile", "name", "accept_capabilities", "force"],
            )?,
            "remove" => plugin_fields(p, &["action", "profile", "name", "force"])?,
            "check" | "update_all" => plugin_fields(p, &["action", "profile"])?,
            _ => return Err(invalid()),
        }
        for k in ["force", "accept_capabilities"] {
            if !p[k].is_null() && !p[k].is_boolean() {
                return Err(invalid());
            }
        }
        let single = matches!(action, "remove" | "update");
        let name = field(p, "name").trim();
        if single && !adopted(name) {
            return Err(invalid());
        }
        let snapshot = self.snapshot()?;
        self.recheck(a, p, g)?;
        if single
            && self
                .installed
                .target_key(name, &snapshot["installed"][name])
                .is_none()
        {
            return Err(denied());
        }
        if action == "remove" {
            let mut proposal =
                removal_plan(&snapshot, &json!({"name":name})).map_err(|_| denied())?;
            proposal["force"] = json!(p["force"] == true);
            self.publish_local(a, p, g, &snapshot, &proposal)?;
            return Ok(json!({"ok":true,"name":name,"restart_required":true}));
        }
        let catalog = PublishedCatalog::new(self.catalog.entries, self.removed);
        let checks = profile_checks(&snapshot, self.removed, catalog.entries())
            .map_err(|_| maintenance_error())?;
        if action == "update" {
            let check = checks
                .iter()
                .find(|row| row["name"] == name)
                .ok_or_else(invalid)?;
            if !check["needs_fixing"].is_null()
                || check["held"] == true
                || !check["latest"].is_string()
            {
                return Err(denied());
            }
            let decision = review_update(
                &snapshot,
                name,
                p["accept_capabilities"] == true,
                p["force"] == true,
            )
            .map_err(|_| maintenance_error())?;
            let (unchanged, reloaded) = match decision {
                UpdateDecision::Current => (true, false),
                UpdateDecision::Review(public) => return Ok(public),
                UpdateDecision::Publish(proposal) => {
                    (false, self.publish_local(a, p, g, &snapshot, &proposal)?)
                }
            };
            return Ok(
                json!({"ok":true,"name":name,"sha":check["latest"],"unchanged":unchanged,
                "warnings":[],"restart_required":!unchanged&&!reloaded,"gateway_reloaded":reloaded}),
            );
        }
        let installs = snapshot["installed"]
            .as_object()
            .ok_or_else(maintenance_error)?;
        let cache = profile_check_cache(&checks, installs);
        let version = snapshot_generation(&snapshot).map_err(|_| maintenance_error())?;
        self.local()?.record_checks(version, &cache)?;
        self.recheck(a, p, g)?;
        self.installed.sync_hints(&snapshot, &cache);
        if action == "check" {
            return Ok(
                json!({"check_results":public_check_results(&checks),"plugins":self.installed.rows(&catalog)["plugins"]}),
            );
        }
        let mut plan = plan_update_all(&checks, &snapshot["installed"]);
        let mut results = vec![];
        for row in plan.movable {
            let name = field(&row, "name");
            self.recheck(a, p, g)?;
            let now = self.snapshot()?;
            let status = match candidate_state(&snapshot, &now, name) {
                CandidateState::Held => {
                    plan.skipped
                        .push(json!({"name":name,"reason":"pinned revision"}));
                    continue;
                }
                CandidateState::Current => "current",
                CandidateState::Changed => "failed",
                CandidateState::Ready
                    if self
                        .installed
                        .target_key(name, &now["installed"][name])
                        .is_none() =>
                {
                    "failed"
                }
                CandidateState::Ready => match review_update(&now, name, false, false) {
                    Ok(UpdateDecision::Review(_)) => "needs_review",
                    Ok(UpdateDecision::Current) => "current",
                    Err(_) => "failed",
                    Ok(UpdateDecision::Publish(proposal)) => {
                        if self.publish_local(a, p, g, &now, &proposal).is_ok() {
                            "updated"
                        } else {
                            "failed"
                        }
                    }
                },
            };
            results.push(json!({"name":name,"status":status,"detail":""}));
        }
        self.recheck(a, p, g)?;
        Ok(json!({"results":results,"skipped":plan.skipped,"current":plan.current}))
    }
}

impl<H, O: PluginOwner> WithPluginPreferences<'_, H, O> {
    fn installation(&mut self, a: &AuthorityConnection, p: &Value, g: u64) -> ControlResult {
        use crate::hermes_cli::{
            desktop_plugin_install::{desktop_install_plan, desktop_removal_plan},
            plugins_cmd_inspect::review_source,
            plugins_cmd_install::agent_install_plan,
        };
        let action = field(p, "action");
        let mut allowed = vec!["profile", "action"];
        if action == "remove_desktop" {
            allowed.extend(["name", "force"])
        } else {
            allowed.extend(["identifier", "repo", "catalog_name", "ref"]);
            if action != "inspect" {
                allowed.push("force")
            }
            if action == "install" {
                allowed.extend(["enable", "inspected_sha", "capability_consent"])
            }
        }
        plugin_fields(p, &allowed)?;
        for key in ["force", "enable"] {
            if !p[key].is_null() && !p[key].is_boolean() {
                return Err(invalid());
            }
        }
        let has_name = |key| !field(p, key).trim().is_empty();
        if action == "remove_desktop" {
            if !has_name("name") {
                return Err(invalid());
            }
        } else if !["identifier", "repo", "catalog_name"]
            .into_iter()
            .any(has_name)
        {
            return Err(invalid());
        }
        let refused = |reason: &'static str| match reason {
            "exists" | "source_moved" | "paired_desktop" => AuthorityRefusal::new(reason),
            _ => maintenance_error(),
        };
        let snapshot = self.snapshot()?;
        self.recheck(a, p, g)?;
        let plan = if action == "remove_desktop" {
            desktop_removal_plan(&snapshot, field(p, "name"), p["force"] == true)
                .map_err(refused)?
        } else {
            let source = review_source(
                &snapshot,
                p,
                self.catalog.entries,
                self.removed,
                &self.catalog.facts.os_family,
            );
            if action == "inspect" {
                return Ok(match source {
                    Ok(source) => source.report().clone(),
                    Err(_) => {
                        json!({"ok":false,"agent":false,"desktop":false,"warnings":[],"insecure":false,
                        "error":"Verified plugin source unavailable"})
                    }
                });
            }
            let source = source.map_err(refused)?;
            if action == "install" {
                if self.installed.entries.iter().any(|e| {
                    e["name"] == source.name
                        && (!matches!(e["source"].as_str(), Some("user" | "git"))
                            || snapshot["installed"][source.name].is_null())
                }) {
                    return Err(AuthorityRefusal::new("exists"));
                }
                agent_install_plan(&source, p).map_err(refused)?
            } else {
                desktop_install_plan(&source, p).map_err(refused)?
            }
        };
        let reloaded = self.publish_local(a, p, g, &snapshot, &plan).map_err(|e| {
            if e.reason == "revision_conflict" && action != "remove_desktop" {
                AuthorityRefusal::new("source_moved")
            } else {
                e
            }
        })?;
        let name = field(&plan, "name");
        let mut result = json!({"ok":true,"plugin_name":name,"warnings":[]});
        if action != "remove_desktop" {
            result["sha"] = plan["revision"].clone();
        }
        if action == "install" {
            // The request is not evidence of successful activation. Use only
            // the owner's refreshed inventory, with an exact registry key.
            let enabled =
                find_plugin_entry(&self.installed.entries, &self.installed.installs, name)
                    .filter(|e| e["name"] == name)
                    .is_some_and(|e| {
                        self.row(e["key"].as_str().unwrap_or(name))["status"] == "enabled"
                    });
            result["enabled"] = json!(enabled);
            result["gateway_reloaded"] = json!(reloaded);
            result["restart_required"] = json!(enabled && !reloaded);
        } else {
            result["path"] = plan["path"].clone();
            if action == "install_desktop" {
                result["paired_with_agent"] = json!(plan["package"].is_string())
            } else {
                result["unpaired_from"] = plan["unpaired_from"].clone()
            }
        }
        Ok(result)
    }
}

/// The local desktop publisher consumes only desktop plans. It cannot
/// acknowledge agent update checks or claim that the gateway reloaded code.
impl PluginMaintenance for crate::hermes_cli::desktop_plugin_install::DesktopPublisher<'_> {
    fn record_checks(&mut self, _: u64, _: &[Value]) -> ControlResult<()> {
        Err(denied())
    }
    fn refresh(&mut self, _: &Value, _: &mut InstalledPlugins) -> bool {
        false
    }
}

use super::mcp_rpc_helpers::{
    self as mcp_rpc, Failure as McpError, Reply as McpReply, RuntimeState,
};
use crate::{
    hermes_cli::{
        mcp_config::env_key_for_server, web_routers::mcp::ServerHost,
        web_server_mcp::checked_server,
    },
    tools::mcp::{models::canonical_digest, transport::valid_name},
};

/// The host must approve the variable for this exact server and destination,
/// and atomically commit the secret and configuration or neither. Never log it.
pub struct McpSecret<'a> {
    pub variable: &'a str,
    pub value: &'a str,
}

pub trait McpOwner: ServerHost {
    fn oauth_sessions(&mut self) -> Option<&mut super::mcp_oauth_sessions::Sessions> {
        None
    }
    /// Validates the profile, instance and requesting user. The generation
    /// must change when ownership, plugin sources or permissions change.
    fn generation(&self, actor: &AuthorityConnection) -> Option<u64>;
    fn runtime_state(&self, _name: &str, _digest: &str) -> RuntimeState {
        RuntimeState::Configured
    }
    fn preset(&self, _key: &str) -> Option<Value> {
        None
    }
    fn save_with_secret(
        &mut self,
        _name: &str,
        _expected: &str,
        _next: &Value,
        _secret: McpSecret<'_>,
    ) -> bool {
        false
    }
}

pub struct WithMcpServers<'a, H, O> {
    pub host: &'a mut H,
    pub owner: &'a mut O,
}

impl<H: Handler, O: McpOwner> Handler for WithMcpServers<'_, H, O> {
    super::method_ctx::mounted!(host);
    fn mcp_request(&mut self, a: &AuthorityConnection, method: &str, p: &Value) -> McpReply {
        let cap = mcp_rpc::capability(method).ok_or(McpError::Unavailable)?;
        a.authorize("session:read", p)
            .and_then(|()| a.authorize(cap, p))
            .map_err(|_| McpError::Forbidden)?;
        let generation = self.owner.generation(a).ok_or(McpError::Forbidden)?;
        let current = |owner: &O| {
            if owner.generation(a) == Some(generation) {
                Ok(())
            } else {
                Err(McpError::Forbidden)
            }
        };
        if method == "mcp.catalog" {
            return Ok(json!({"servers":[]}));
        }
        let snapshot = self.owner.snapshot().map_err(|_| McpError::Failed)?;
        let (servers, sources) = snapshot
            .resolved(self.owner)
            .map_err(|_| McpError::Failed)?;
        current(self.owner)?;
        if matches!(method, "mcp.servers.list" | "mcp.servers.status") {
            let result = mcp_rpc::inventory(
                self.owner,
                &servers,
                &sources,
                &snapshot.descriptions,
                method == "mcp.servers.status",
            )?;
            current(self.owner)?;
            return Ok(result);
        }
        let name = p["name"]
            .as_str()
            .map(str::trim)
            .filter(|n| valid_name(n) && !matches!(*n, "." | ".."))
            .ok_or(McpError::Invalid)?;
        let existing = servers.get(name);
        if let Some(entry) = existing {
            if !self.owner.authorized("get", name, &canonical_digest(entry)) {
                return Err(McpError::Forbidden);
            }
        }
        if method.starts_with("mcp.servers.oauth.") {
            let item = existing.ok_or(McpError::Missing)?;
            let binding =
                mcp_rpc::oauth_binding(a, generation, name, item, sources[name].as_str())?;
            if !self.owner.authorized("login", name, &binding.config_digest) {
                return Err(McpError::Forbidden);
            }
            if binding.plugin.is_none()
                && ["", "mcp_servers", &format!("mcp_servers.{name}")]
                    .iter()
                    .any(|k| self.owner.managed(k))
            {
                return Err(McpError::Rejected);
            }
            current(self.owner)?;
            let sessions = self.owner.oauth_sessions().ok_or(McpError::Unavailable)?;
            let mut result = if method == "mcp.servers.oauth.start" {
                let mut cfg = item.clone();
                cfg["auth"] = json!("oauth");
                let redirect = p["client_redirect_uri"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                sessions.start(binding.clone(), &cfg, redirect)?
            } else {
                sessions.request(&binding, method, p)?
            };
            if let Some(Value::Array(tools)) = result.get_mut("tools") {
                let policy = crate::tools::mcp::models::ToolFilterPolicy::from_raw(&item["tools"]);
                tools.retain(|tool| {
                    tool["name"]
                        .as_str()
                        .is_some_and(|n| policy.allows(n) && self.owner.tool_visible(name, n))
                });
            }
            if let Err(e) = current(self.owner) {
                if let (Some(id), Some(sessions)) =
                    (result["session_id"].as_str(), self.owner.oauth_sessions())
                {
                    sessions.remove(id, &binding);
                }
                return Err(e);
            }
            return Ok(result);
        }
        if method == "mcp.servers.test" {
            let item = existing.ok_or(McpError::Missing)?;
            current(self.owner)?;
            let response = mcp_rpc::test_server(self.owner, name, item, p["refresh"] == true);
            current(self.owner)?;
            return Ok(response);
        }
        let add = method == "mcp.servers.add";
        if sources[name].is_string()
            || (add
                && (existing.is_some()
                    || snapshot.config["mcp_servers"].get(name).is_some()
                    || snapshot.portable.get(name).is_some()))
        {
            return Err(McpError::Conflict);
        }
        if !add && existing.is_none() {
            return Err(McpError::Missing);
        }
        if ["", "mcp_servers", &format!("mcp_servers.{name}")]
            .iter()
            .any(|key| self.owner.managed(key))
        {
            return Err(McpError::Rejected);
        }
        let mut next = snapshot.config.clone();
        let default_var = env_key_for_server(name);
        let mut secret = None;
        let action = match method {
            "mcp.servers.add" => {
                let mut entry = if p["config"].is_object() {
                    p["config"].clone()
                } else {
                    json!({})
                };
                if entry["url"].is_null() && entry["command"].is_null() {
                    let key = p["preset"]
                        .as_str()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .ok_or(McpError::Invalid)?;
                    let mut preset = self.owner.preset(key).ok_or(McpError::Invalid)?;
                    preset
                        .as_object_mut()
                        .ok_or(McpError::Failed)?
                        .extend(entry.as_object().ok_or(McpError::Invalid)?.clone());
                    entry = preset;
                }
                let url = entry["url"].as_str().unwrap_or_default().trim().to_owned();
                if let Some(raw) = p["bearer_token"].as_str() {
                    if url.is_empty() || !entry["headers"].is_null() || !entry["auth"].is_null() {
                        return Err(McpError::Invalid);
                    }
                    secret = Some(mcp_secret(&default_var, raw, true)?);
                    entry["auth"] = json!("header");
                }
                let saved = checked_server(name, &entry, |key| {
                    secret.is_some() || self.owner.has_local_key(key, &url)
                })
                .map_err(|_| McpError::Invalid)?;
                next["mcp_servers"][name] = saved;
                "add"
            }
            "mcp.servers.remove" => {
                next["mcp_servers"]
                    .as_object_mut()
                    .ok_or(McpError::Failed)?
                    .remove(name);
                "remove"
            }
            "mcp.servers.set_api_key" => {
                let item = &mut next["mcp_servers"][name];
                let variable = p["env_var"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(&default_var);
                let http = item["url"].is_string();
                // Validate the existing destination independently of its old
                // header template. Never bind a key to an ambiguous transport.
                let mut destination = item.clone();
                if http {
                    destination
                        .as_object_mut()
                        .ok_or(McpError::Invalid)?
                        .remove("headers");
                }
                checked_server(name, &destination, |_| true).map_err(|_| McpError::Invalid)?;
                let key = mcp_secret(
                    variable,
                    p["value"].as_str().ok_or(McpError::Invalid)?,
                    http,
                )?;
                // Do not switch an OAuth server to another auth mode implicitly.
                if http {
                    if !item["auth"].is_null() && item["auth"] != "header" {
                        return Err(McpError::Rejected);
                    }
                    if !item["headers"].is_null() && !item["headers"].is_object() {
                        return Err(McpError::Invalid);
                    }
                    if let Some(headers) = item["headers"].as_object_mut() {
                        headers.retain(|k, _| !k.eq_ignore_ascii_case("authorization"));
                    }
                    item["headers"]["Authorization"] = json!(format!("Bearer ${{{variable}}}"));
                } else {
                    if !item["command"].is_string()
                        || (!item["env"].is_null() && !item["env"].is_object())
                    {
                        return Err(McpError::Invalid);
                    }
                    item["env"][variable] = json!(format!("${{{variable}}}"));
                }
                secret = Some(key);
                "set_api_key"
            }
            _ => return Err(McpError::Unavailable),
        };
        let mut response = json!({"ok":true});
        if action == "remove" {
            response["removed"] = json!(true);
        } else {
            response["name"] = json!(name);
            response["server"] =
                mcp_rpc::summary(self.owner, name, &next["mcp_servers"][name], None, None);
            if action == "set_api_key" {
                response["env_var"] = json!(secret.as_ref().map(|s| s.variable));
            }
        }
        if !self
            .owner
            .authorized(action, name, &canonical_digest(&next))
        {
            return Err(McpError::Forbidden);
        }
        current(self.owner)?;
        super::contracts::registry::v1(method)
            .ok_or(McpError::Unavailable)?
            .check_output(&response)
            .map_err(|_| McpError::Failed)?;
        let expected = canonical_digest(&snapshot.config);
        let saved = match secret {
            Some(key) => self.owner.save_with_secret(name, &expected, &next, key),
            None => self.owner.atomic_replace(&expected, &next),
        };
        if !saved {
            return Err(McpError::Rejected);
        }
        Ok(response)
    }
}

fn mcp_secret<'a>(variable: &'a str, raw: &'a str, http: bool) -> Result<McpSecret<'a>, McpError> {
    if variable.len() > 256
        || !variable.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        || !variable
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
        || raw.len() > 16384
        || raw.chars().any(char::is_control)
    {
        return Err(McpError::Invalid);
    }
    let value = if http {
        let token = raw.trim();
        let token = match token.split_once(' ') {
            Some((prefix, rest)) if prefix.eq_ignore_ascii_case("bearer") => rest.trim(),
            _ => token,
        };
        if token.eq_ignore_ascii_case("bearer") || token.chars().any(char::is_whitespace) {
            return Err(McpError::Invalid);
        }
        token
    } else {
        raw
    };
    if value.trim().is_empty() {
        return Err(McpError::Invalid);
    }
    Ok(McpSecret { variable, value })
}
