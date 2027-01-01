use crate::hermes_cli::web_server::{Kind, Param, Route};
pub const ROUTER: &[Route] = &[
    Route::new("GET", "/api/tools/toolsets", "get_toolsets")
        .router("tools")
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("PUT", "/api/tools/toolsets/{name}", "toggle_toolset")
        .router("tools")
        .body("ToolsetToggle", true)
        .params(&[
            Param::new("name", Kind::Str, true),
            Param::new("profile", Kind::Str, false),
        ]),
    Route::new(
        "GET",
        "/api/tools/toolsets/{name}/config",
        "get_toolset_config",
    )
    .router("tools")
    .params(&[
        Param::new("name", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
    ]),
    Route::new(
        "GET",
        "/api/tools/toolsets/{name}/models",
        "get_toolset_models",
    )
    .router("tools")
    .params(&[
        Param::new("name", Kind::Str, true),
        Param::new("provider", Kind::Str, false),
        Param::new("profile", Kind::Str, false),
    ]),
    Route::new(
        "PUT",
        "/api/tools/toolsets/{name}/model",
        "select_toolset_model",
    )
    .router("tools")
    .body("ToolsetModelSelect", true)
    .params(&[
        Param::new("name", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
    ]),
    Route::new(
        "PUT",
        "/api/tools/toolsets/{name}/provider",
        "select_toolset_provider",
    )
    .router("tools")
    .body("ToolsetProviderSelect", true)
    .params(&[
        Param::new("name", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
    ]),
    Route::new("PUT", "/api/tools/toolsets/{name}/env", "save_toolset_env")
        .router("tools")
        .body("ToolsetEnvUpdate", true)
        .params(&[
            Param::new("name", Kind::Str, true),
            Param::new("profile", Kind::Str, false),
        ]),
    Route::new(
        "POST",
        "/api/tools/toolsets/{name}/post-setup",
        "run_toolset_post_setup",
    )
    .router("tools")
    .body("ToolsetPostSetup", true)
    .params(&[
        Param::new("name", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
    ]),
    Route::new(
        "GET",
        "/api/tools/terminal/backends",
        "get_terminal_backends",
    )
    .router("tools")
    .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new(
        "PUT",
        "/api/tools/terminal/backend",
        "select_terminal_backend",
    )
    .router("tools")
    .body("TerminalBackendSelect", true)
    .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new(
        "GET",
        "/api/tools/browser/real-profile",
        "get_browser_real_profile",
    )
    .router("tools")
    .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new(
        "GET",
        "/api/tools/computer-use/status",
        "get_computer_use_status",
    )
    .router("tools")
    .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new(
        "POST",
        "/api/tools/computer-use/permissions/grant",
        "grant_computer_use_permissions",
    )
    .router("tools")
    .params(&[Param::new("profile", Kind::Str, false)]),
];

crate::hermes_cli::config::readers! {
    SectionCfg {
        model,
    }
    Config {
        terminal,
    }
    TerminalCfg {
        backend,
    }
}

pub fn lookup_model_catalog_toolsets(key: &str) -> Option<&'static str> {
    match key {
        "image_gen" => Some("image_gen"),
        "video_gen" => Some("video_gen"),
        _ => None,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Config {
        stt || {},
    }
    Meta {
        price => "",
        speed => "",
        strengths => "",
    }
    ProviderRow {
        image_gen_plugin_name,
        imagegen_backend,
        video_gen_plugin_name,
    }
    Section {
        enabled => true,
    }
    TerminalCfg {
        backend || "local",
    }
}

crate::native::inputs::required! {
    Backend {
        catalog_fn,
    }
    Prov {
        alt_env_vars,
        name,
        web_backend,
    }
    Row {
        name,
        status,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    ProviderRow {
        image_gen_plugin_name_or_imagegen_backend ["image_gen_plugin_name", "imagegen_backend"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Config {
        terminal,
    }
    Prov {
        alt_env_vars,
        env_vars => [],
        post_setup,
        web_backend,
        web_tier,
    }
    SectionCfg {
        model,
    }
    Selected {
        browser_engine,
    }
}

crate::native::inputs::assign! {
    Payload {
        set_active_extract_backend ["active_extract_backend"],
        set_active_search_backend ["active_search_backend"],
        set_selection_keys ["selection_keys"],
        set_stt_auto_provider ["stt_auto_provider"],
    }
    Response {
        set_capability ["capability"],
        set_feature ["feature"],
    }
    Result {
        set_key ["key"],
    }
    Row {
        set_alt_env_vars ["alt_env_vars"],
        set_capabilities ["capabilities"],
        set_web_backend ["web_backend"],
    }
}

crate::native::inputs::checks! {
    Prov {
        has_alt_env_vars ["alt_env_vars"] truthy,
    }
    Selected {
        has_browser_engine ["browser_engine"] truthy,
    }
}

crate::native::inputs::normalized! {
    TerminalCfg {
        backend_strip_lower ["backend"] trim_lower true true => "local",
    }
}

use super::_common::{edit_settings, section, settings_owner, ProfileSettings};
use crate::hermes_cli::{
    tools_config::{matches_config_only_toolsets, parse_enabled_flag, Catalog},
    tools_config_post_setup::Installed,
    tools_config_providers as providers,
    web_deps::{Host, Invocation},
    web_server_sessions::Response as Reply,
};
use serde_json::{json, Value};
use std::collections::BTreeMap;

pub trait ToolEnvironment {
    fn present(&self, key: &str) -> bool;
}

#[derive(Default)]
pub struct ModelCatalog {
    pub entries: BTreeMap<String, Value>,
    pub default: Option<String>,
}
#[derive(Default)]
pub struct ToolGroup {
    pub label: String,
    pub description: String,
    pub platform: String,
    pub platform_label: String,
    pub providers: Vec<Value>,
    pub models: BTreeMap<String, ModelCatalog>,
}

impl ToolGroup {
    fn visible(&self) -> impl Iterator<Item = &Value> {
        self.providers.iter().filter(|r| {
            r["name"].as_str().is_some_and(|s| !s.trim().is_empty())
                && r["managed_nous_feature"].is_null()
                && r["requires_nous_auth"] != true
        })
    }
    fn models(
        &self,
        name: &str,
        cfg: &Value,
        provider: Option<&str>,
    ) -> Option<(&Value, &str, &ModelCatalog)> {
        lookup_model_catalog_toolsets(name)?;
        let row = self.visible().find(|r| {
            provider.map_or_else(
                || providers::active_selection(cfg, name, r),
                |p| r["name"] == p,
            )
        })?;
        let (_, plugin) = providers::provider_key(name, row)?;
        Some((row, plugin, self.models.get(plugin)?))
    }
    fn model_list(&self, name: &str, cfg: &Value, provider: Option<&str>) -> Value {
        let Some((row, plugin, catalog)) = self.models(name, cfg, provider) else {
            return json!({"name":name,"has_models":false,"models":[],"current":null,"default":null});
        };
        let models = catalog
            .entries
            .iter()
            .map(|(id, meta)| {
                json!({"id":id,"display":meta["display"].as_str().unwrap_or(id),
 "speed":text(meta,"speed"),"strengths":text(meta,"strengths"),"price":text(meta,"price")})
            })
            .collect::<Vec<_>>();
        let current = cfg[name]["model"]
            .as_str()
            .filter(|m| {
                providers::active_selection(cfg, name, row) && catalog.entries.contains_key(*m)
            })
            .or_else(|| {
                catalog
                    .default
                    .as_deref()
                    .filter(|m| catalog.entries.contains_key(*m))
            });
        json!({"name":name,"has_models":!models.is_empty(),"models":models,"current":current,"default":catalog.default,"plugin":plugin,"provider":row["name"]})
    }
    fn select(&self, name: &str, cfg: &mut Value, body: &Value) -> Reply {
        let label = text(body, "provider");
        let row = self.visible().find(|r| r["name"] == label).ok_or(400u16)?;
        let cap = body["capability"].as_str();
        let next = providers::provider_selection(cfg, name, row, cap).map_err(|_| 400u16)?;
        let mut result = json!({"ok":true,"name":name,"provider":label,"written":providers::config_changes(cfg,&next)});
        if let Some(cap) = cap {
            result["capability"] = cap.into()
        }
        *cfg = next;
        Ok(result)
    }
    fn select_model(&self, name: &str, cfg: &mut Value, body: &Value) -> Reply {
        let model = text(body, "model").trim();
        let (_, plugin, catalog) = self
            .models(name, cfg, body["provider"].as_str())
            .ok_or(400u16)?;
        if model.is_empty() || !catalog.entries.contains_key(model) {
            return Err(400);
        }
        if !cfg[name].is_null() && !cfg[name].is_object() {
            return Err(409);
        }
        section(cfg, name)["model"] = model.into();
        Ok(json!({"ok":true,"name":name,"model":model,"plugin":plugin}))
    }
}
fn text<'a>(row: &'a Value, key: &str) -> &'a str {
    row[key].as_str().unwrap_or_default()
}

pub struct ToolProfile<'a> {
    pub settings: &'a dyn ProfileSettings,
    pub catalog: Catalog<'a>,
    pub groups: BTreeMap<String, ToolGroup>,
    pub installed: Installed,
    pub environment: &'a dyn ToolEnvironment,
    pub os: &'a str,
    pub auto_stt: Option<&'a str>,
}
impl ToolProfile<'_> {
    fn status(&self, row: &Value, cfg: &Value) -> &'static str {
        providers::provider_readiness_status(row, cfg, &self.installed, self.os, |key| {
            self.environment.present(key)
        })
    }
    fn list(&self, cfg: &Value) -> Value {
        let groups = self.catalog.groups;
        let mut platforms = BTreeMap::new();
        Value::Array(self.groups.iter().map(|(name,g)|{
 let platform=&g.platform;
 let enabled=if matches_config_only_toolsets(name){parse_enabled_flag(&cfg[name]["enabled"],true)}else{
 let key=platforms.entry(platform).or_insert_with(||groups.for_platform(cfg,platform,false));
 !groups.toolsets_within_platform(std::slice::from_ref(name),key,platform).is_empty()
 };
 let configured=g.providers.is_empty()||g.visible().any(|r|self.status(r,cfg)=="ready");
 json!({"name":name,"label":g.label,"description":g.description,"platform":platform,"platform_label":g.platform_label,"enabled":enabled,"available":enabled,"configured":configured,"tools":groups.resolve_toolset(name)})
 }).collect())
    }
    fn vars(&self, rows: &Value) -> Value {
        Value::Array(rows.as_array().into_iter().flatten().filter_map(|v|{
 let key=v["key"].as_str()?;
 Some(json!({"key":key,"prompt":v["prompt"].as_str().unwrap_or(key),"url":v["url"],"default":v["default"],"is_set":self.environment.present(key)}))
 }).collect())
    }
    fn config(&self, name: &str, g: &ToolGroup, cfg: &Value) -> Value {
        let mut active = None;
        let rows=g.visible().map(|r|{
 let is_active=providers::active_selection(cfg,name,r);
 if is_active&&active.is_none(){active=r["name"].as_str()}
 let mut row=json!({"name":r["name"],"tag":text(r,"tag"),"badge":text(r,"badge"),"env_vars":self.vars(&r["env_vars"]),
 "post_setup":r["post_setup"],"requires_nous_auth":false,"managed_nous_feature":null,"is_active":is_active,"status":self.status(r,cfg)});
 if r["alt_env_vars"].is_array(){row["alt_env_vars"]=self.vars(&r["alt_env_vars"])}
 if name=="web"{
 if let Some(id)=r["web_backend"].as_str(){row["web_backend"]=id.into();row["capabilities"]=json!(providers::web_provider_capabilities(id))}
 }
 if matches!(name,"tts"|"stt"){
 let marker=format!("{name}_provider");
 if let Some(id)=r[&marker].as_str(){row[marker]=id.into()}
 }
 row
 }).collect::<Vec<_>>();
        let mut out = json!({"name":name,"has_category":!g.providers.is_empty(),"providers":rows,"active_provider":active});
        if !g.providers.is_empty() {
            out["selection_keys"] =
                json!(providers::provider_selection_keys(cfg, name, &g.providers))
        }
        if name == "stt" {
            out["stt_auto_provider"] = json!(self.auto_stt)
        }
        if name == "web" {
            for cap in ["search", "extract"] {
                out[format!("active_{cap}_backend")] = json!(
                    crate::tools::tool_backend_helpers::read_web_capability_selection(cfg, cap)
                        .ok()
                        .flatten()
                )
            }
        }
        out
    }
    fn toggle(&self, name: &str, g: &ToolGroup, cfg: &mut Value, body: &Value) -> Reply {
        let enabled = body["enabled"].as_bool().ok_or(422u16)?;
        if matches_config_only_toolsets(name) {
            if !cfg[name].is_null() && !cfg[name].is_object() {
                return Err(409);
            }
            section(cfg, name)["enabled"] = enabled.into();
        } else {
            *cfg = self
                .catalog
                .propose(cfg, &g.platform, &[name.into()], enabled)
                .map_err(|_| 400u16)?;
        }
        Ok(
            json!({"ok":true,"name":name,"platform":g.platform,"enabled":enabled,"post_setup_started":null}),
        )
    }
}
pub struct ToolDashboard<'a> {
    pub profiles: BTreeMap<String, ToolProfile<'a>>,
    pub default_profile: &'a str,
    pub writable: bool,
}
impl Host for ToolDashboard<'_> {
    fn authorize(&self, call: &Invocation<'_>) -> bool {
        settings_owner(call, self.default_profile).is_ok()
            && match (call.request.route.method, call.request.route.operation) {
                ("GET", "get_toolsets" | "get_toolset_config" | "get_toolset_models") => true,
                ("PUT", "toggle_toolset" | "select_toolset_model" | "select_toolset_provider") => {
                    self.writable
                }
                _ => false,
            }
    }
    fn invoke(&self, call: Invocation<'_>) -> Reply {
        if !self.authorize(&call) {
            return Err(403);
        }
        let args = call.arguments()?;
        let p = self
            .profiles
            .get(settings_owner(&call, self.default_profile)?)
            .ok_or(404u16)?;
        let op = call.request.route.operation;
        let name = text(&args, "name");
        if call.request.route.method == "GET" {
            let cfg = p.settings.load()?;
            if !cfg.is_object() {
                return Err(503);
            }
            if op == "get_toolsets" {
                return Ok(p.list(&cfg));
            }
            let g = p.groups.get(name).ok_or(400u16)?;
            return Ok(if op == "get_toolset_config" {
                p.config(name, g, &cfg)
            } else {
                g.model_list(name, &cfg, args["provider"].as_str())
            });
        }
        let g = p.groups.get(name).ok_or(400u16)?;
        let body = call.json.ok_or(422u16)?;
        edit_settings(p.settings, |cfg| match op {
            "toggle_toolset" => p.toggle(name, g, cfg, body),
            "select_toolset_provider" => g.select(name, cfg, body),
            "select_toolset_model" => g.select_model(name, cfg, body),
            _ => Err(403),
        })
    }
}

use crate::{
    agent::terminal_env_provider::{clean_label, valid_backend_name, Check, Status},
    hermes_cli::{
        config_credential_values::normalize_env_value_for_write, config_env_routing::valid_name,
        tools_config_post_setup::valid_post_setup_keys,
    },
    terminal_backends::backends::BackendRegistry,
};
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolAction {
    Chromium,
    CodexLogin,
    ComputerDriver,
    GrantPermissions,
}
impl ToolAction {
    pub fn action_id(self) -> &'static str {
        match self {
            Self::GrantPermissions => "computer-use-grant",
            _ => "tools-post-setup",
        }
    }
    pub fn arguments(self) -> &'static [&'static str] {
        match self {
            Self::GrantPermissions => &["computer-use", "permissions", "grant"],
            Self::Chromium => &["tools", "post-setup", "chromium"],
            Self::CodexLogin => &["tools", "post-setup", "openai_codex"],
            Self::ComputerDriver => &["tools", "post-setup", "cua_driver"],
        }
    }
}

/// Each host is bound to one profile by the embedding application.
pub trait RuntimeHost {
    /// Recheck the host's environment allowlist, launch-only keys and managed locks.
    fn allow_key(&self, _key: &str) -> Result<(), u16> {
        Err(403)
    }
    /// Revalidate all keys under the profile lock and commit all or none.
    fn commit_env(&self, _updates: &BTreeMap<String, String>) -> Result<(), u16> {
        Err(403)
    }
    fn start(&self, _action: ToolAction) -> Reply {
        Err(403)
    }
    fn browsers(&self) -> Result<BrowserSnapshot, u16> {
        Err(503)
    }
    fn computer(&self) -> Result<ComputerSnapshot, u16> {
        Err(503)
    }
    fn terminals(&self) -> TerminalCatalog {
        TerminalCatalog::default()
    }
    fn ssh_defaults(&self) -> (String, String) {
        Default::default()
    }
    fn probe(&self, _name: &str) -> Option<Check> {
        None
    }
}
#[derive(Default)]
pub struct TerminalCatalog {
    pub plugins: BTreeMap<String, (String, String)>,
}
impl TerminalCatalog {
    pub fn registered(registry: &BackendRegistry) -> Self {
        Self {
            plugins: registry
                .providers()
                .map(|(name, c)| (name.into(), (c.display_name.clone(), c.description.clone())))
                .collect(),
        }
    }
    fn rows(self) -> BTreeMap<String, (String, String)> {
        let mut rows = self.plugins;
        rows.retain(|id, (label, desc)| {
            valid_backend_name(id) && clean_label(label) && (desc.is_empty() || clean_label(desc))
        });
        for (id, label, description) in [
            ("local", "Local", "Run on this host"),
            ("ssh", "SSH", "Connect to a remote host"),
            ("docker", "Docker", "Run in a container"),
            ("modal", "Modal", "Run in a Modal sandbox"),
            ("daytona", "Daytona", "Run in a Daytona sandbox"),
        ] {
            rows.insert(id.into(), (label.into(), description.into()));
        }
        rows
    }
}
fn backend_check(
    host: &dyn RuntimeHost,
    env: &dyn ToolEnvironment,
    name: &str,
    cfg: &Value,
) -> (Status, String) {
    use Status::*;
    match name {
        "local" => (Ready, String::new()),
        "ssh" => {
            let (host, user) = host.ssh_defaults();
            let pick = |key, default: String| {
                let v = text(cfg, key).trim();
                if v.is_empty() {
                    default.trim().to_owned()
                } else {
                    v.to_owned()
                }
            };
            let address = pick("ssh_host", host);
            let user = pick("ssh_user", user);
            let mut missing = Vec::new();
            if !clean_label(&address) {
                missing.push("terminal.ssh_host")
            }
            if !clean_label(&user) {
                missing.push("terminal.ssh_user")
            }
            if !missing.is_empty() {
                return (NeedsSetup, format!("Set {}.", missing.join(" and ")));
            }
            (Ready, format!("{user}@{address}"))
        }
        "modal" if env.present("MODAL_TOKEN_ID") && env.present("MODAL_TOKEN_SECRET") => {
            (Ready, String::new())
        }
        "daytona" if env.present("DAYTONA_API_KEY") => (Ready, String::new()),
        _ => match host.probe(name).filter(Check::valid) {
            Some(c) => (c.status, c.detail),
            None if name == "modal" => (
                NeedsSetup,
                "Set MODAL_TOKEN_ID and MODAL_TOKEN_SECRET.".into(),
            ),
            None if name == "daytona" => (NeedsSetup, "Set DAYTONA_API_KEY.".into()),
            None => (Unavailable, "Backend probe unavailable.".into()),
        },
    }
}
fn terminal_list(host: &dyn RuntimeHost, p: &ToolProfile<'_>) -> Reply {
    let cfg = p.settings.load()?;
    if !cfg.is_object() {
        return Err(503);
    }
    let terminal = &cfg["terminal"];
    let mut active = text(terminal, "backend").trim().to_ascii_lowercase();
    let rows = host.terminals().rows();
    if !rows.contains_key(&active) {
        active = "local".into()
    }
    let backends=rows.into_iter().map(|(name,(label,description))|{
 let (status,detail)=backend_check(host,p.environment,&name,terminal);
 let status=match status{Status::Ready=>"ready",Status::NeedsSetup=>"needs_setup",Status::Unavailable=>"unavailable"};
 json!({"name":name,"label":label,"description":description,"active":name==active,"status":status,"detail":detail})
 }).collect::<Vec<_>>();
    Ok(json!({"active":active,"backends":backends}))
}
fn select_terminal(host: &dyn RuntimeHost, p: &ToolProfile<'_>, body: &Value) -> Reply {
    let id = text(body, "backend").trim().to_ascii_lowercase();
    edit_settings(p.settings, |cfg| {
        if !host.terminals().rows().contains_key(&id) {
            return Err(400);
        }
        if !cfg["terminal"].is_null() && !cfg["terminal"].is_object() {
            return Err(409);
        }
        section(cfg, "terminal")["backend"] = id.clone().into();
        Ok(json!({"ok":true,"backend":id}))
    })
}
fn save_env(
    host: &dyn RuntimeHost,
    p: &ToolProfile<'_>,
    name: &str,
    g: &ToolGroup,
    body: &Value,
) -> Reply {
    let input = body["env"].as_object().ok_or(422u16)?;
    let allowed = g
        .visible()
        .flat_map(|r| r["env_vars"].as_array().into_iter().flatten())
        .filter_map(|v| v["key"].as_str())
        .filter(|key| valid_name(key))
        .collect::<BTreeSet<_>>();
    if input.keys().any(|k| !allowed.contains(k.as_str())) {
        return Err(400);
    }
    let mut updates = BTreeMap::new();
    let mut skipped = Vec::new();
    let mut seen = BTreeSet::new();
    for (key, v) in input {
        let raw = v.as_str().ok_or(422u16)?.trim();
        if raw.is_empty() {
            skipped.push(key);
            continue;
        }
        if p.os == "win32" && !seen.insert(key.to_ascii_uppercase()) {
            return Err(400);
        }
        if raw.contains(['\0', '\r', '\n']) || super::_common::is_preview(raw) {
            return Err(400);
        }
        let clean = normalize_env_value_for_write(key, raw).map_err(|_| 400u16)?;
        if clean.trim().is_empty() {
            return Err(400);
        }
        updates.insert(key.clone(), clean);
    }
    for key in updates.keys() {
        host.allow_key(key)?
    }
    if !updates.is_empty() {
        host.commit_env(&updates)?
    }
    let mut status = json!({});
    for key in allowed {
        status[key] = p.environment.present(key).into()
    }
    Ok(
        json!({"ok":true,"name":name,"saved":updates.keys().collect::<Vec<_>>(),"skipped":skipped,"is_set":status}),
    )
}
fn post_setup(host: &dyn RuntimeHost, g: &ToolGroup, body: &Value) -> Reply {
    let key = text(body, "key");
    if !g
        .visible()
        .any(|r| valid_post_setup_keys(std::slice::from_ref(r)).contains(key))
    {
        return Err(400);
    }
    let action = match key {
        "chromium" => ToolAction::Chromium,
        "openai_codex" => ToolAction::CodexLogin,
        "cua_driver" => ToolAction::ComputerDriver,
        _ => return Err(400),
    };
    let mut response = host.start(action)?;
    if !response.is_object() {
        return Err(503);
    }
    response["key"] = key.into();
    Ok(response)
}
pub struct ToolRuntime<'a> {
    pub tools: ToolDashboard<'a>,
    pub hosts: BTreeMap<String, &'a dyn RuntimeHost>,
    pub allow_actions: bool,
}
impl Host for ToolRuntime<'_> {
    fn authorize(&self, call: &Invocation<'_>) -> bool {
        if self.tools.authorize(call) {
            return true;
        }
        if settings_owner(call, self.tools.default_profile).is_err() {
            return false;
        }
        match (call.request.route.method, call.request.route.operation) {
            (
                "GET",
                "get_terminal_backends" | "get_browser_real_profile" | "get_computer_use_status",
            ) => true,
            ("PUT", "save_toolset_env" | "select_terminal_backend") => self.tools.writable,
            ("POST", "run_toolset_post_setup" | "grant_computer_use_permissions") => {
                self.tools.writable
                    && self.allow_actions
                    && call.principal.is_some_and(|p| p.local_owner)
            }
            _ => false,
        }
    }
    fn invoke(&self, call: Invocation<'_>) -> Reply {
        if self.tools.authorize(&call) {
            return self.tools.invoke(call);
        }
        if !self.authorize(&call) {
            return Err(403);
        }
        let args = call.arguments()?;
        let id = settings_owner(&call, self.tools.default_profile)?;
        let p = self.tools.profiles.get(id).ok_or(404u16)?;
        let host = *self.hosts.get(id).ok_or(503u16)?;
        match call.request.route.operation {
            "get_terminal_backends" => terminal_list(host, p),
            "select_terminal_backend" => select_terminal(host, p, call.json.ok_or(422u16)?),
            "get_browser_real_profile" => {
                let cfg = p.settings.load()?;
                if !cfg.is_object() {
                    return Err(503);
                }
                Ok(host.browsers()?.candidates(p.os, &cfg))
            }
            "get_computer_use_status" => Ok(host.computer()?.status(p.os)),
            "grant_computer_use_permissions" => {
                if p.os != "darwin" || host.computer()?.alternate {
                    return Err(400);
                }
                host.start(ToolAction::GrantPermissions)
            }
            op @ ("save_toolset_env" | "run_toolset_post_setup") => {
                let name = text(&args, "name");
                let g = p.groups.get(name).ok_or(400u16)?;
                let body = call.json.ok_or(422u16)?;
                if op == "save_toolset_env" {
                    save_env(host, p, name, g, body)
                } else {
                    post_setup(host, g, body)
                }
            }
            _ => Err(403),
        }
    }
}

use crate::{
    hermes_cli::browser_connect::BrowserSnapshot,
    tools::computer_use::permissions::ComputerSnapshot,
};
