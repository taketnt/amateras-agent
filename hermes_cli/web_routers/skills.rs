use crate::hermes_cli::web_server::{Kind, Param, Route};
pub const HUB_ROUTER: &[Route] = &[
    Route::new("POST", "/api/skills/hub/install", "install_skill_hub")
        .router("skills")
        .body("SkillInstallRequest", true)
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("POST", "/api/skills/hub/uninstall", "uninstall_skill_hub")
        .router("skills")
        .body("SkillUninstallRequest", true)
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("POST", "/api/skills/hub/update", "update_skills_hub")
        .router("skills")
        .body("SkillsUpdateRequest", false)
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("GET", "/api/skills/hub/updates", "list_skill_hub_updates")
        .router("skills")
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("GET", "/api/skills/hub/official", "list_official_skills")
        .router("skills")
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("GET", "/api/skills/hub/sources", "list_skills_hub_sources")
        .router("skills")
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("GET", "/api/skills/hub/search", "search_skills_hub")
        .router("skills")
        .params(&[
            Param::new("q", Kind::Str, false).fallback(""),
            Param::new("source", Kind::Str, false).fallback("all"),
            Param::new("limit", Kind::Int, false).fallback("20"),
            Param::new("profile", Kind::Str, false),
        ]),
    Route::new("GET", "/api/skills/hub/preview", "preview_skill_hub")
        .router("skills")
        .params(&[
            Param::new("identifier", Kind::Str, false).fallback(""),
            Param::new("profile", Kind::Str, false),
        ]),
    Route::new("GET", "/api/skills/hub/scan", "scan_skill_hub")
        .router("skills")
        .params(&[
            Param::new("identifier", Kind::Str, false).fallback(""),
            Param::new("profile", Kind::Str, false),
        ]),
];
pub const ROUTER: &[Route] = &[
    Route::new("GET", "/api/skills", "get_skills")
        .router("skills")
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("PUT", "/api/skills/lock", "lock_skill")
        .router("skills")
        .body("SkillLock", true)
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("PUT", "/api/skills/toggle", "toggle_skill")
        .router("skills")
        .body("SkillToggle", true)
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("GET", "/api/skills/content", "get_skill_content")
        .router("skills")
        .params(&[
            Param::new("name", Kind::Str, true),
            Param::new("profile", Kind::Str, false),
            Param::new("path", Kind::Str, false),
        ]),
    Route::new("POST", "/api/skills", "create_skill")
        .router("skills")
        .body("SkillCreate", true)
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("PUT", "/api/skills/content", "update_skill_content")
        .router("skills")
        .body("SkillContentUpdate", true)
        .params(&[Param::new("profile", Kind::Str, false)]),
];

crate::native::inputs::fields! {
    Payload {
        identifier || "",
    }
}

crate::native::inputs::required! {
    Entry {
        id,
        load_name,
        path,
        revoked,
    }
    Found {
        path,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Entry {
        load_name,
        name,
        relative_path,
        tier,
    }
    Result {
        success,
    }
    Row {
        status,
    }
}

crate::native::inputs::assign! {
    Entry {
        set_available ["available"],
        set_rate_limited ["rate_limited"],
        set_searchable ["searchable"],
    }
    Payload {
        set_category ["category"],
        set_installed ["installed"],
    }
    Row {
        set_revoked ["revoked"],
    }
}

crate::native::inputs::checks! {
    Entry {
        has_load_name ["load_name"] truthy,
        has_revoked ["revoked"] truthy,
    }
    Result {
        has_success ["success"] truthy,
    }
    Row {
        status_is_update_available ["status"] eq => "update_available",
    }
}

use super::save_gate::SaveGate;
use crate::{
    agent::{
        prompt_builder::read_regular_text,
        skill_utils::{
            read_skill_file, valid_identifier, Availability, Catalog, Roots, Skill, Tier,
        },
    },
    hermes_cli::{
        dashboard_auth::base::Source,
        skill_catalog::{installed::extend_installed_rows, provenance::Plugins, service::Service},
        skills_config::{get_disabled_skills, save_disabled_skills, Names},
        web_deps::{Host, Invocation},
        web_server_sessions::Response,
    },
    tools::skill_usage::{activity_count, load_usage, set_locked},
};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::Path,
};

/// Persist the profile's configuration through the serving application's settings store.
/// Implementations must reject a stale snapshot instead of overwriting other changes.
pub trait SkillSettings {
    fn load(&self) -> Response;
    fn replace(&self, previous: &Value, next: &Value) -> std::result::Result<(), u16>;
    fn invalidate(&self) {}
}
pub struct SkillProfile<'a> {
    pub roots: Roots,
    pub availability: Availability,
    pub essential: Names,
    pub suppressed: Names,
    pub revoked: BTreeMap<String, String>,
    pub settings: &'a dyn SkillSettings,
    pub provider: Option<(&'a Service<'a>, &'a Plugins)>,
    gate: SaveGate<()>,
}
fn local_text(path: &Path) -> Option<String> {
    read_regular_text(path, &mut (2 * 1024 * 1024u64))
        .ok()
        .map(|s| s.trim_start_matches('\u{feff}').to_owned())
}
fn load_name(skill: &Skill) -> &str {
    skill.load_name.as_deref().unwrap_or(&skill.relative)
}
fn folder(skill: &Skill) -> &str {
    skill.relative.rsplit('/').next().unwrap_or_default()
}
fn matches_name(skill: &Skill, key: &str) -> bool {
    [
        load_name(skill),
        &skill.name,
        &skill.relative,
        folder(skill),
    ]
    .contains(&key)
}

struct Inventory {
    entries: Vec<Skill>,
}
impl Inventory {
    fn find(
        &self,
        name: &str,
        path: Option<&str>,
        managed: bool,
    ) -> std::result::Result<&Skill, u16> {
        let mut candidates = self.entries.iter().filter(|e| match path {
            Some(path) => e.directory().to_str() == Some(path),
            None => matches_name(e, name),
        });
        let entry = candidates.next().ok_or(404u16)?;
        if candidates.next().is_some() {
            return Err(409);
        }
        if managed && entry.tier == Tier::Project {
            return Err(404);
        }
        Ok(entry)
    }
}

impl<'a> SkillProfile<'a> {
    pub fn new(roots: Roots, settings: &'a dyn SkillSettings) -> Self {
        Self {
            roots,
            settings,
            availability: Availability::default(),
            essential: Names::new(),
            suppressed: Names::new(),
            revoked: BTreeMap::new(),
            provider: None,
            gate: SaveGate::new(()),
        }
    }
    fn inventory(&self) -> std::result::Result<Inventory, u16> {
        // A revoked entry stays visible to the editor only. Do not change the model catalog.
        let mut policy = self.availability.clone();
        policy.revoked.clear();
        let catalog = Catalog::scan(&self.roots, &policy).map_err(|_| 503u16)?;
        let mut seen = HashSet::new();
        let entries = catalog
            .entries()
            .iter()
            .filter(|e| e.load_name.is_some() && seen.insert((load_name(e), e.directory())))
            .cloned()
            .collect();
        Ok(Inventory { entries })
    }
    fn reason(&self, e: &Skill) -> Option<&str> {
        for key in [e.relative.as_str(), load_name(e), &e.name] {
            if let Some(msg) = self.revoked.get(key).filter(|v| !v.is_empty()) {
                return Some(msg);
            }
            if self.availability.revoked.contains(key) {
                return Some("Revoked");
            }
        }
        None
    }
    fn rows(&self) -> std::result::Result<Vec<Value>, u16> {
        let disabled = get_disabled_skills(&self.settings.load()?, None, &self.essential);
        let inventory = self.inventory()?;
        let root = &self.roots.local;
        let usage = load_usage(root);
        let mut bundled = self.suppressed.clone();
        if let Some(text) = local_text(&root.join(".bundled_manifest")) {
            bundled.extend(
                text.lines()
                    .filter_map(|s| s.split(':').next())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned),
            )
        }
        let lock = local_text(&root.join(".hub/lock.json"))
            .and_then(|s| serde_json::from_str::<Value>(&s).ok())
            .unwrap_or_default();
        let mut hub = Names::new();
        if let Some(installed) = lock["installed"].as_object() {
            for (name, v) in installed {
                hub.insert(name.clone());
                if let Some(path) = v["install_path"].as_str() {
                    let dir = root.join(path);
                    if let Some(skill) = inventory
                        .entries
                        .iter()
                        .find(|s| s.tier == Tier::Local && s.directory() == dir)
                    {
                        hub.insert(skill.name.clone());
                    }
                }
            }
        }
        let mut rows = vec![];
        for entry in inventory.entries {
            let name = load_name(&entry);
            let reason = self.reason(&entry);
            let provenance = if hub.contains(name) {
                "hub"
            } else if bundled.contains(name) {
                "bundled"
            } else if entry.tier == Tier::External {
                "external"
            } else {
                "agent"
            };
            let mut row = json!({"name":name,"path":entry.directory(),"description":reason.unwrap_or(&entry.description),"category":entry.category,
 "locked":usage[folder(&entry)]["locked"]==true,"enabled":reason.is_none()&&!disabled.contains(name),"usage":activity_count(&usage[name]),"provenance":provenance});
            if let Some(s) = reason {
                row["revoked"] = s.into()
            }
            rows.push(row)
        }
        Ok(rows)
    }
    pub fn list(&self) -> Response {
        let mut rows = self.gate.read(|_| self.rows())??;
        if let Some((service, plugins)) = self.provider {
            extend_installed_rows(service, &mut rows, &HashMap::new(), plugins, None);
        }
        Ok(rows.into())
    }
    pub fn content(&self, name: &str, path: Option<&str>) -> Response {
        self.gate.read(|_| {
            let inventory = self.inventory()?;
            let entry = inventory.find(name, path, true)?;
            let file = entry.directory().join("SKILL.md");
            let text = read_skill_file(&file).map_err(|_| 500u16)?;
            Ok(json!({"name":name,"content":text.trim_start_matches('\u{feff}'),"path":file}))
        })?
    }
    fn preferences(&self, body: &Value, lock: bool) -> Response {
        let name = body["name"]
            .as_str()
            .filter(|s| valid_identifier(s))
            .ok_or(400u16)?;
        let path = body["path"].as_str();
        self.gate.save(|_| {
            let inventory = self.inventory()?;
            if lock {
                let entry = inventory.find(name, path, true)?;
                let locked = body["locked"].as_bool().ok_or(422u16)?;
                set_locked(&self.roots.local, folder(entry), locked).map_err(|_| 500u16)?;
                return Ok(json!({"ok":true,"name":name,"locked":locked}));
            }
            let enabled = body["enabled"].as_bool().ok_or(422u16)?;
            let result = json!({"ok":true,"name":name,"enabled":enabled});
            let target = if path.is_some() {
                let entry = inventory.find(name, path, false)?;
                if self.reason(entry).is_some() {
                    return if enabled { Err(409) } else { Ok(result) };
                }
                load_name(entry)
            } else {
                let named = inventory
                    .entries
                    .iter()
                    .filter(|s| load_name(s) == name)
                    .collect::<Vec<_>>();
                if enabled && !named.is_empty() && named.iter().all(|e| self.reason(e).is_some()) {
                    return Err(409);
                }
                name
            };
            let old = self.settings.load()?;
            let mut next = old.clone();
            let mut disabled = get_disabled_skills(&next, None, &self.essential);
            if enabled {
                disabled.remove(target);
            } else {
                disabled.insert(target.into());
            }
            save_disabled_skills(&mut next, &disabled, None, &self.essential)
                .map_err(|_| 500u16)?;
            self.settings.replace(&old, &next)?;
            Ok(result)
        })?
    }
}

pub struct SkillLibrary<'a> {
    pub profiles: BTreeMap<String, SkillProfile<'a>>,
    pub default_profile: &'a str,
    pub writable: bool,
}
impl SkillLibrary<'_> {
    fn owner<'a>(&'a self, call: &'a Invocation<'_>) -> std::result::Result<&'a str, u16> {
        let p = call
            .principal
            .filter(|p| {
                p.valid() && matches!(p.source, Source::Session | Source::Native | Source::Bearer)
            })
            .ok_or(403u16)?;
        let body = call
            .json
            .and_then(|v| v["profile"].as_str())
            .filter(|s| !s.is_empty());
        let query = call.request.query.get("profile").map(String::as_str);
        if let Some(own) = p.profile.as_deref() {
            if [body, query].into_iter().flatten().any(|s| s != own) {
                return Err(403);
            }
        }
        let name = body
            .or(query)
            .or(p.profile.as_deref())
            .unwrap_or(self.default_profile);
        if name.trim().is_empty() || name.eq_ignore_ascii_case("all") {
            return Err(403);
        }
        Ok(name)
    }
    fn profile(&self, call: &Invocation<'_>) -> std::result::Result<&SkillProfile<'_>, u16> {
        self.profiles.get(self.owner(call)?).ok_or(404)
    }
}
impl Host for SkillLibrary<'_> {
    fn authorize(&self, call: &Invocation<'_>) -> bool {
        let route = call.request.route;
        self.owner(call).is_ok()
            && match (route.method, route.operation) {
                ("GET", "get_skills" | "get_skill_content") => true,
                ("PUT", "lock_skill" | "toggle_skill") => self.writable,
                _ => false,
            }
    }
    fn invoke(&self, call: Invocation<'_>) -> Response {
        if !self.authorize(&call) {
            return Err(403);
        }
        let args = call.arguments()?;
        let profile = self.profile(&call)?;
        match call.request.route.operation {
            "get_skills" => profile.list(),
            "get_skill_content" => {
                profile.content(args["name"].as_str().ok_or(422u16)?, args["path"].as_str())
            }
            op => profile.preferences(call.json.ok_or(422u16)?, op == "lock_skill"),
        }
    }
}

use crate::tools::skill_manager_tool::{save_document, EditorTarget, SkillDocument};
/// Editor capability is separate from toggling and locking installed skills.
pub struct SkillEditor<'a> {
    pub library: SkillLibrary<'a>,
    pub description_limit: usize,
}
impl SkillProfile<'_> {
    fn write_document(&self, body: &Value, create: bool, limit: usize) -> Response {
        let name = body["name"]
            .as_str()
            .filter(|s| valid_identifier(s))
            .ok_or(400u16)?;
        let text = body["content"].as_str().ok_or(422u16)?;
        let doc = SkillDocument::parse(text)?;
        let result = self.gate.save(|_| {
            let inventory = self.inventory()?;
            let target = if create {
                None
            } else {
                Some(inventory.find(name, body["path"].as_str(), true)?)
            };
            let local = self.roots.local.as_path();
            let root = self.roots.create.as_deref().unwrap_or(local);
            let dir = target.map(Skill::directory);
            let change_name = target.is_none_or(|e| e.name != doc.declared);
            if change_name
                && (self.availability.revoked.contains(&doc.declared)
                    || self.revoked.contains_key(&doc.declared))
            {
                return Err(409);
            }
            if inventory.entries.iter().any(|e| {
                let collision = create && matches_name(e, name)
                    || change_name && matches_name(e, &doc.declared);
                collision && dir.as_ref() != Some(&e.directory())
            }) {
                return Err(400);
            }
            let destination = if let Some(d) = dir.as_ref() {
                if !d.starts_with(local) && !d.starts_with(root) {
                    return Err(403);
                }
                EditorTarget::Edit(d)
            } else {
                if self.revoked.contains_key(name) || self.availability.revoked.contains(name) {
                    return Err(409);
                }
                EditorTarget::Create {
                    root,
                    category: body["category"].as_str(),
                    local,
                }
            };
            if let Some((service, plugins)) = self.provider {
                crate::hermes_cli::skill_catalog::provenance::refuse(
                    Path::new(service.home),
                    dir.as_slice(),
                    create.then_some(name),
                    plugins,
                )
                .map_err(|_| 409u16)?;
            }
            save_document(destination, name, text, limit)
        })??;
        self.settings.invalidate();
        Ok(result)
    }
}
impl Host for SkillEditor<'_> {
    fn authorize(&self, call: &Invocation<'_>) -> bool {
        let route = call.request.route;
        self.library.authorize(call)
            || self.library.writable
                && self.library.owner(call).is_ok()
                && matches!(
                    (route.method, route.operation),
                    ("POST", "create_skill") | ("PUT", "update_skill_content")
                )
    }
    fn invoke(&self, call: Invocation<'_>) -> Response {
        if !self.authorize(&call) {
            return Err(403);
        }
        if self.library.authorize(&call) {
            return self.library.invoke(call);
        }
        call.arguments()?;
        self.library.profile(&call)?.write_document(
            call.json.ok_or(422u16)?,
            call.request.route.operation == "create_skill",
            self.description_limit,
        )
    }
}
