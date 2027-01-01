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
