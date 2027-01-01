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

use crate::{
    hermes_cli::web_server_profiles::{hub_action_name, installed_hub_identifiers},
    tools::{
        skill_revocation::Revocation,
        skills_guard::{content_hash, inspect},
        skills_hub_install::quarantine_bundle,
        skills_hub_models::{Files, SkillMeta},
        skills_hub_search::matches_api_source_ids,
    },
};

/// Trust and repository are assigned by the configured host, never by submitted metadata.
#[derive(Clone, Debug)]
pub struct HubSkill {
    pub meta: SkillMeta,
    pub trust: HubTrust,
    pub repo: Option<String>,
    pub files: Option<Files>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum HubTrust {
    Community,
    Trusted,
    Builtin,
}
impl HubTrust {
    fn label(self) -> &'static str {
        match self {
            Self::Community => "community",
            Self::Trusted => "trusted",
            Self::Builtin => "builtin",
        }
    }
}
fn excluded(source: &str) -> bool {
    matches!(
        source.trim().to_ascii_lowercase().as_str(),
        "skills.sh" | "skills-sh" | "clawhub"
    )
}
fn blocked_id(id: &str) -> bool {
    let lower = id.trim().to_ascii_lowercase();
    let prefix = lower.split('/').next().unwrap_or("");
    if excluded(prefix) {
        return true;
    }
    if let Some((_, url)) = lower.split_once("://") {
        let authority = url.split(['/', '?', '#']).next().unwrap_or("");
        let host = authority
            .rsplit('@')
            .next()
            .unwrap_or("")
            .split(':')
            .next()
            .unwrap_or("")
            .trim_end_matches('.');
        return ["skills.sh", "clawhub.ai", "clawhub.com"]
            .iter()
            .any(|domain| host == *domain || host.ends_with(&format!(".{domain}")));
    }
    false
}
impl HubSkill {
    fn allowed_source(&self) -> bool {
        !excluded(&self.meta.source) && !blocked_id(&self.meta.identifier)
    }
    pub fn metadata(&self) -> Value {
        let m = &self.meta;
        json!({"name":m.name,"identifier":m.identifier,"source":m.source,"description":m.description,"tags":m.tags,"repo":self.repo,"trust_level":self.trust.label()})
    }
}
#[derive(Default)]
pub struct HubSource {
    pub id: String,
    pub available: bool,
    pub rate_limited: bool,
    pub timed_out: bool,
    pub entries: Vec<HubSkill>,
}
impl HubSource {
    fn display(&self, index: bool) -> Value {
        let label = match self.id.as_str() {
            "official" => "Official catalog",
            "hermes-index" => "Hermes Index",
            "well-known" => "Well-Known",
            "url" => "Direct URL",
            "github" => "GitHub",
            "lobehub" => "LobeHub",
            "browse-sh" => "browse.sh",
            other => other,
        };
        let mut row = json!({"id":self.id,"label":label,"searchable":!(index&&matches_api_source_ids(&self.id))});
        if self.id == "github" {
            row["rate_limited"] = self.rate_limited.into()
        }
        if self.id == "hermes-index" {
            row["available"] = self.available.into()
        }
        row
    }
}
#[derive(Default)]
pub struct HubCatalog {
    pub sources: Vec<HubSource>,
    pub updates: Vec<Value>,
    pub revoked: Vec<Revocation>,
    pub denied: Names,
}
impl HubCatalog {
    fn active(&self) -> impl Iterator<Item = &HubSource> {
        let mut seen = HashSet::new();
        self.sources.iter().filter(move |src| {
            !src.id.trim().is_empty() && !excluded(&src.id) && seen.insert(&src.id)
        })
    }
    fn index(&self) -> Option<&HubSource> {
        self.active()
            .find(|s| s.id == "hermes-index" && s.available)
    }
    pub fn sources(&self, installed: &Value) -> Value {
        let index = self.index();
        let sources = self
            .active()
            .map(|s| s.display(index.is_some()))
            .collect::<Vec<_>>();
        let featured = index
            .filter(|s| !s.timed_out)
            .into_iter()
            .flat_map(|s| &s.entries)
            .filter(|v| v.allowed_source())
            .take(12)
            .map(HubSkill::metadata)
            .collect::<Vec<_>>();
        json!({"sources":sources,"index_available":index.is_some(),"featured":featured,"installed":installed})
    }
    pub fn official(&self, installed: &Value) -> Value {
        let entries = self
            .active()
            .filter(|s| s.id == "official")
            .flat_map(|s| &s.entries)
            .filter(|v| v.allowed_source())
            .map(|entry| {
                let id = &entry.meta.identifier;
                let rel = id.split_once('/').map_or(id.as_str(), |p| p.1);
                let mut row = entry.metadata();
                row["category"] = rel.split_once('/').map_or("general", |p| p.0).into();
                row["installed"] = installed.get(id).is_some().into();
                row
            })
            .collect::<Vec<_>>();
        json!({"skills":entries})
    }
    pub fn updates(&self) -> Value {
        let rows = self
            .updates
            .iter()
            .filter(|v| v["status"] == "update_available")
            .map(|v| {
                let mut row = json!({});
                for key in ["name", "identifier", "source"] {
                    row[key] = v[key].as_str().unwrap_or_default().into()
                }
                row
            })
            .collect::<Vec<_>>();
        json!({"updates":rows})
    }
    pub fn search(&self, query: &str, source: &str, limit: i64, installed: &Value) -> Response {
        if excluded(source) {
            return Err(400);
        }
        let query = query.trim();
        if query.is_empty() {
            return Ok(json!({"results":[],"source_counts":{},"timed_out":[],"installed":{}}));
        }
        let all = matches!(source, "" | "all");
        let index = self.index().is_some();
        let mut rows: Vec<&HubSkill> = Vec::new();
        let mut positions: HashMap<&str, usize> = HashMap::new();
        let mut counts = json!({});
        let mut timed_out = Vec::new();
        let mut index_hits = None;
        for fallback in [false, true] {
            if fallback && index_hits != Some(0) {
                break;
            }
            for src in self.active() {
                let id = src.id.as_str();
                if id == "hermes-index" && !src.available {
                    continue;
                }
                if fallback {
                    if !all || !matches!(id, "lobehub" | "well-known") {
                        continue;
                    }
                } else if all {
                    if index && matches_api_source_ids(id) {
                        continue;
                    }
                } else if source != id && id != "hermes-index" {
                    continue;
                }
                if src.timed_out {
                    timed_out.push(id);
                    continue;
                }
                let mut count = 0usize;
                for row in src.entries.iter().filter(|e| {
                    e.allowed_source()
                        && (all || id == source || e.meta.source == source)
                        && e.meta.matches_query(query)
                }) {
                    count += 1;
                    if let Some(&pos) = positions.get(row.meta.identifier.as_str()) {
                        if rows[pos].trust < row.trust {
                            rows[pos] = row
                        }
                    } else {
                        positions.insert(&row.meta.identifier, rows.len());
                        rows.push(row);
                    }
                }
                if id == "hermes-index" {
                    index_hits = Some(count)
                }
                counts[id] = count.into();
            }
        }
        let results = rows
            .into_iter()
            .take(limit.clamp(1, 50) as usize)
            .map(HubSkill::metadata)
            .collect::<Vec<_>>();
        Ok(
            json!({"results":results,"source_counts":counts,"timed_out":timed_out,"installed":installed}),
        )
    }
}

impl HubCatalog {
    fn resolve(&self, identifier: &str) -> std::result::Result<(&HubSkill, Option<Files>), u16> {
        let id = identifier.trim();
        if id.is_empty() || id.len() > 2048 || id.chars().any(char::is_control) {
            return Err(400);
        }
        if blocked_id(id) || self.denied.contains(id) {
            return Err(409);
        }
        let mut best = None;
        for src in self.active().filter(|s| !s.timed_out) {
            for row in src
                .entries
                .iter()
                .filter(|r| r.meta.identifier == id && r.allowed_source())
            {
                if best.is_none_or(|old: &HubSkill| {
                    old.trust < row.trust
                        || old.trust == row.trust && old.files.is_none() && row.files.is_some()
                }) {
                    best = Some(row)
                }
            }
        }
        let entry = best.ok_or(404u16)?;
        let files = entry
            .files
            .as_ref()
            .map(quarantine_bundle)
            .transpose()
            .map_err(|_| 400u16)?;
        let hash = files.as_ref().map(content_hash).unwrap_or_default();
        let repo = entry.repo.as_deref().unwrap_or("");
        let mut parts = id.split('/');
        let inferred = match (parts.next(), parts.next()) {
            (Some(owner), Some(name)) => format!("{owner}/{name}"),
            _ => String::new(),
        };
        if self.denied.contains(&entry.meta.name)
            || self
                .revoked
                .iter()
                .any(|r| r.matches(repo, &hash) || r.matches(&inferred, &hash))
        {
            return Err(409);
        }
        Ok((entry, files))
    }
    pub fn preview(&self, id: &str) -> Response {
        let (entry, files) = self.resolve(id)?;
        let mut result = entry.metadata();
        let files = files.unwrap_or_default();
        let text = files
            .get("SKILL.md")
            .map(|v| std::str::from_utf8(v).unwrap_or("(binary file)"))
            .unwrap_or("");
        result["skill_md"] = text.into();
        result["files"] = json!(files.keys().collect::<Vec<_>>());
        Ok(result)
    }
    pub fn scan(&self, id: &str) -> Response {
        let (entry, files) = self.resolve(id)?;
        let files = files.ok_or(404u16)?;
        let warnings = inspect(&files).map_err(|_| 400u16)?;
        let findings=warnings.iter().map(|w|json!({"severity":"high","category":"content","file":w.file,"line":null,"description":w.reason})).collect::<Vec<_>>();
        let (verdict, policy, reason) = if !findings.is_empty() {
            (
                "dangerous",
                "block",
                "Content checks reported a potential threat.",
            )
        } else if entry.trust == HubTrust::Builtin {
            (
                "safe",
                "allow",
                "Built-in source passed local content checks.",
            )
        } else {
            ("safe", "ask", "Review the source before installation.")
        };
        Ok(
            json!({"name":entry.meta.name,"identifier":entry.meta.identifier,"source":entry.meta.source,
 "trust_level":entry.trust.label(),"verdict":verdict,"policy":policy,"policy_reason":reason,"summary":reason,
 "severity_counts":{"critical":0,"high":findings.len(),"medium":0,"low":0},"findings":findings,"tier1":null}),
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HubAction {
    Install { identifier: String, digest: String },
    Uninstall { name: String },
    Update,
}
impl HubAction {
    pub fn log_key(&self, profile: &str) -> String {
        match self {
            Self::Install { identifier, .. } => hub_action_name("install", identifier, profile),
            Self::Uninstall { name } => hub_action_name("uninstall", name, profile),
            Self::Update => None,
        }
        .unwrap_or_else(|| "skills-update".into())
    }
}
/// Accept a typed request, never a shell command. The installer is responsible
/// for revalidating ownership, the pinned bundle and current revocations.
pub trait HubActions {
    fn submit(&self, profile: &str, action: HubAction) -> Response;
}
pub struct SkillHub<'a> {
    pub editor: SkillEditor<'a>,
    pub catalogs: BTreeMap<String, HubCatalog>,
    pub actions: Option<&'a dyn HubActions>,
}
impl Host for SkillHub<'_> {
    fn authorize(&self, call: &Invocation<'_>) -> bool {
        let route = call.request.route;
        self.editor.authorize(call)
            || self.editor.library.owner(call).is_ok()
                && match (route.method, route.operation) {
                    (
                        "GET",
                        "list_skill_hub_updates"
                        | "list_official_skills"
                        | "list_skills_hub_sources"
                        | "search_skills_hub"
                        | "preview_skill_hub"
                        | "scan_skill_hub",
                    ) => true,
                    ("POST", "install_skill_hub" | "uninstall_skill_hub" | "update_skills_hub") => {
                        self.editor.library.writable && self.actions.is_some()
                    }
                    _ => false,
                }
    }
    fn invoke(&self, call: Invocation<'_>) -> Response {
        if !self.authorize(&call) {
            return Err(403);
        }
        if self.editor.authorize(&call) {
            return self.editor.invoke(call);
        }
        let args = call.arguments()?;
        let owner = self.editor.library.owner(&call)?;
        let profile = self.editor.library.profile(&call)?;
        let catalog = self.catalogs.get(owner).ok_or(503u16)?;
        let installed = || {
            let lock = local_text(&profile.roots.local.join(".hub/lock.json"))
                .and_then(|s| serde_json::from_str::<Value>(&s).ok())
                .unwrap_or_default();
            installed_hub_identifiers(&lock)
        };
        let id = args["identifier"].as_str().unwrap_or_default();
        let op = call.request.route.operation;
        match op {
            "list_skill_hub_updates" => Ok(catalog.updates()),
            "list_official_skills" => Ok(catalog.official(&installed())),
            "list_skills_hub_sources" => Ok(catalog.sources(&installed())),
            "search_skills_hub" => {
                let q = args["q"].as_str().unwrap_or("");
                let badges = if q.trim().is_empty() {
                    Value::Null
                } else {
                    installed()
                };
                catalog.search(
                    q,
                    args["source"].as_str().unwrap_or("all"),
                    args["limit"].as_i64().unwrap_or(20),
                    &badges,
                )
            }
            "preview_skill_hub" => catalog.preview(id),
            "scan_skill_hub" => catalog.scan(id),
            _ => {
                let field = |key: &str| {
                    call.json
                        .and_then(|v| v[key].as_str())
                        .map(str::trim)
                        .filter(|s| {
                            !s.is_empty() && !s.starts_with('-') && !s.chars().any(char::is_control)
                        })
                        .ok_or(400u16)
                };
                let request = match op {
                    "install_skill_hub" => {
                        let identifier = field("identifier")?;
                        let (_, files) = catalog.resolve(identifier)?;
                        let files = files.ok_or(404u16)?;
                        if !inspect(&files).map_err(|_| 400u16)?.is_empty() {
                            return Err(409);
                        }
                        HubAction::Install {
                            identifier: identifier.into(),
                            digest: content_hash(&files),
                        }
                    }
                    "uninstall_skill_hub" => {
                        let name = field("name")?;
                        if !valid_identifier(name) || name.contains('/') {
                            return Err(400);
                        }
                        HubAction::Uninstall { name: name.into() }
                    }
                    "update_skills_hub" => HubAction::Update,
                    _ => return Err(403),
                };
                self.actions.ok_or(503u16)?.submit(owner, request)
            }
        }
    }
}
