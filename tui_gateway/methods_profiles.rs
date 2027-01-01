//! Profile editor RPCs. The serving host supplies a leased profile directory,
//! a lossless profile document codec and the effective capability inventory.
use super::{contracts::registry::v1, method_ctx::Handler};
use crate::{
    gateway::{
        hosted_room_attachments::encode_content_base64, session_controls::AuthorityConnection,
    },
    hermes_cli::{
        config_backend::{self, read_versioned, update_config},
        config_store::ConfigPatch,
        model_selection_guards::{
            combined_selection_warning, selection_warnings, SelectionContext,
        },
        profile_provision::{profile_model_pin, ModelCatalog},
        profiles::valid_id,
        skills_config::{normalize_skill_names, save_disabled_skills, Names},
        tools_config::Catalog,
        web_routers::chat_image_decode::{decode_base64, extension},
    },
    tools::{
        mcp::models::{mcp_server_enabled, write_mcp_server_enabled},
        toolsets::Toolsets,
    },
    utils::{env::is_truthy_value, files::mkstemp_beside},
};
use serde_json::{json, Map, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

const GET: &str = "profiles.get_asset";
const SET: &str = "profiles.set_asset";
const DESCRIBE: &str = "profiles.describe";
const CONFIGURE: &str = "profiles.configure";
const LIMIT: usize = 2_000_000;
const DOCUMENT: usize = 4 << 20;
const TYPES: [(&str, &str); 3] = [
    (".png", "image/png"),
    (".jpg", "image/jpeg"),
    (".webp", "image/webp"),
];
pub type Reply = Result<Value, Failure>;
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Failure {
    Unmounted,
    Denied,
    Invalid,
    Name,
    Missing,
    Asset,
    Data,
    Encoding,
    Large,
    Format,
    Read,
    Write,
    Configure,
    Describe,
}
impl Failure {
    pub(super) fn public(self) -> (i32, &'static str) {
        match self {
            Self::Unmounted => (-32601, "unknown_method"),
            Self::Denied => (4001, "permission_denied"),
            Self::Invalid => (4000, "invalid_params"),
            Self::Name => (4063, "name_required"),
            Self::Missing => (4064, "profile_not_found"),
            Self::Asset => (4066, "unknown_asset"),
            Self::Data => (4067, "data_required"),
            Self::Encoding => (4068, "invalid_base64"),
            Self::Large => (4069, "asset_too_large"),
            Self::Format => (4070, "unsupported_image"),
            Self::Read => (5066, "asset_read_failed"),
            Self::Write => (5065, "asset_write_failed"),
            Self::Configure => (5064, "profile_configuration_failed"),
            Self::Describe => (5063, "profile_description_failed"),
        }
    }
}
pub(super) fn capability(method: &str) -> Option<&'static str> {
    match method {
        GET | DESCRIBE => Some("session:read"),
        SET | CONFIGURE => Some("session:control"),
        _ => None,
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct Binding {
    pub subject: String,
    pub profile: String,
    pub home: PathBuf,
    pub generation: u64,
    pub writable: bool,
}
#[derive(Default)]
pub struct Inventory {
    pub config: Value,
    pub skills: Vec<String>,
    pub toolsets: Vec<Value>,
    pub pinned: bool,
}
/// Hold an exclusive profile lease for mutations across all transports.
/// The canonical directory and its parents must remain trusted throughout
/// the call. Binding checks include the host's profile and editor policy.
pub trait ProfileHost {
    fn binding(&self, a: &AuthorityConnection, method: &str) -> Result<Binding, Failure>;
    fn inventory(&self, b: &Binding) -> Result<Inventory, Failure>;
    /// Opt in to local settings writes for this specific lease.
    fn settings(&self, _: &Binding) -> Result<Option<Settings>, Failure> {
        Ok(None)
    }
    /// Check the exact proposed changes, including imported MCP transports.
    fn approve_settings(&self, _: &Binding, _: &Value, _: &Value) -> bool {
        false
    }
    fn decode_yaml(&self, text: &str) -> Reply;
    fn encode_yaml(&self, document: &Value) -> Result<String, Failure>;
}
/// A host-approved view for one profile lease. The MCP launch catalog
/// contains only approved raw templates, never expanded environment values.
#[derive(Clone, Default)]
pub struct Settings {
    pub models: BTreeMap<String, ModelCatalog>,
    pub contexts: Vec<SelectionContext>,
    pub essential: Names,
    pub groups: Toolsets,
    pub builtin: Names,
    pub plugins: Names,
    pub launch_mcp: BTreeMap<String, Value>,
    pub locks: Names,
}

#[derive(Default)]
struct Changes {
    sections: BTreeSet<&'static str>,
    warning: Option<String>,
}

fn selected_names(value: &Value) -> Option<Names> {
    let names = normalize_skill_names(value);
    if names.iter().any(|s| s.chars().any(char::is_control)) {
        return None;
    }
    Some(names)
}
fn reference(s: &str) -> bool {
    let Some(key) = s.strip_prefix("${").and_then(|k| k.strip_suffix('}')) else {
        return false;
    };
    !key.is_empty() && key.bytes().all(|b| b == b'_' || b.is_ascii_alphanumeric())
}
// Never materialize launch-profile header or environment credentials.
fn importable(template: &Value) -> bool {
    let Some(map) = template.as_object() else {
        return false;
    };
    if !map.keys().all(|key| {
        matches!(
            key.as_str(),
            "command"
                | "args"
                | "url"
                | "transport"
                | "env"
                | "headers"
                | "enabled"
                | "disabled"
                | "timeout"
                | "connect_timeout"
                | "tools"
        )
    }) {
        return false;
    }
    for key in ["env", "headers"] {
        if let Some(values) = map.get(key) {
            if !values.as_object().is_some_and(|m| {
                m.values().all(|v| {
                    v.as_str().is_some_and(|s| {
                        reference(s) || s.strip_prefix("Bearer ").is_some_and(reference)
                    })
                })
            }) {
                return false;
            }
        }
    }
    if let Some(url) = map.get("url") {
        return url.as_str().is_some_and(|v| {
            (v.starts_with("https://") || v.starts_with("http://"))
                && !v.contains(['@', '?', '#'])
                && !v.chars().any(char::is_control)
        });
    }
    template["command"]
        .as_str()
        .is_some_and(|s| !s.trim().is_empty())
}
fn servers(doc: &Value, wanted: &Names, launch: &BTreeMap<String, Value>) -> Option<Value> {
    let mut entries = match &doc["mcp_servers"] {
        Value::Null => Map::new(),
        Value::Object(m) => m.clone(),
        _ => return None,
    };
    for name in wanted {
        if entries.contains_key(name) {
            continue;
        }
        if let Some(template) = launch.get(name) {
            if !importable(template) {
                return None;
            }
            entries.insert(name.clone(), template.clone());
        }
    }
    for (name, entry) in &mut entries {
        if entry.is_object() {
            write_mcp_server_enabled(entry, wanted.contains(name));
        }
    }
    let mut next = doc.clone();
    if !entries.is_empty() {
        next["mcp_servers"] = Value::Object(entries);
    }
    Some(next)
}

impl Settings {
    fn plan(&self, p: &Value, doc: &mut Value) -> Changes {
        let mut changes = Changes::default();
        let locks = self.locks.iter().map(String::as_str).collect::<Vec<_>>();
        let mut stage =
            |section: &'static str, doc: &mut Value, proposed: Value, paths: &[&str]| {
                let mut patch = ConfigPatch::default();
                for path in paths {
                    let pointer = format!("/{}", path.replace('.', "/"));
                    if proposed.pointer(&pointer) == doc.pointer(&pointer) {
                        continue;
                    }
                    match proposed.pointer(&pointer) {
                        Some(v) => {
                            patch.set.insert((*path).into(), v.clone());
                        }
                        None => patch.unset.push((*path).into()),
                    }
                }
                if let Ok(next) = patch.apply(doc, &locks) {
                    // Dotted legacy keys must not redirect a nested editor write.
                    if paths.iter().any(|path| {
                        let pointer = format!("/{}", path.replace('.', "/"));
                        next.pointer(&pointer) != proposed.pointer(&pointer)
                    }) {
                        return;
                    }
                    *doc = next;
                    changes.sections.insert(section);
                }
            };
        let model = p["model"].as_str().unwrap_or_default().trim();
        let provider = p["provider"]
            .as_str()
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase();
        if let Some(catalog) = self.models.get(&provider) {
            if let Ok(pin) = profile_model_pin(&doc["model"], &provider, model, catalog) {
                let selected = pin["default"].as_str().unwrap_or_default();
                let largest = self
                    .contexts
                    .iter()
                    .filter(|ctx| ctx.current_model.as_deref().map(str::trim) != Some(selected))
                    .max_by_key(|ctx| ctx.context_tokens);
                if !is_truthy_value(&p["confirm_expensive_model"], false) {
                    changes.warning = combined_selection_warning(&selection_warnings(
                        selected,
                        Some(&provider),
                        catalog.base_url.as_deref(),
                        doc,
                        None,
                        largest,
                    ))
                    .map(|w| w.message);
                }
                if changes.warning.is_none() {
                    let mut next = doc.clone();
                    next["model"] = pin;
                    stage("model", doc, next, &["model"]);
                }
            }
        }
        if let Some(names) = p
            .get("disabled_skills")
            .filter(|v| v.is_array())
            .and_then(selected_names)
        {
            let mut next = doc.clone();
            if save_disabled_skills(&mut next, &names, None, &self.essential).is_ok() {
                stage("skills", doc, next, &["skills.disabled"]);
            }
        }
        if let Some(names) = p
            .get("enabled_toolsets")
            .filter(|v| v.is_array())
            .and_then(selected_names)
        {
            let catalog = Catalog {
                groups: &self.groups,
                builtin: self.builtin.clone(),
                plugins: self.plugins.clone(),
            };
            if let Ok(next) = catalog.replace_cli(doc, &names) {
                stage(
                    "toolsets",
                    doc,
                    next,
                    &[
                        "platform_toolsets.cli",
                        "known_builtin_toolsets.cli",
                        "known_plugin_toolsets.cli",
                        "agent.disabled_toolsets",
                    ],
                );
            }
        }
        if let Some(next) = p
            .get("enabled_mcp_servers")
            .filter(|v| v.is_array())
            .and_then(selected_names)
            .and_then(|wanted| servers(doc, &wanted, &self.launch_mcp))
        {
            stage("mcp_servers", doc, next, &["mcp_servers"]);
        }
        changes
    }
}

pub struct WithProfiles<'a, H, P> {
    pub host: &'a mut H,
    pub profiles: &'a mut P,
}

fn regular(path: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(m) if m.is_file() => {
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                if m.nlink() != 1 {
                    return Err(io::ErrorKind::PermissionDenied.into());
                }
            }
            Ok(true)
        }
        Ok(_) => Err(io::ErrorKind::InvalidData.into()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}
fn read(path: &Path, limit: usize, err: Failure) -> Result<Option<Vec<u8>>, Failure> {
    if !regular(path).map_err(|_| err)? {
        return Ok(None);
    }
    let mut bytes = vec![];
    fs::File::open(path)
        .and_then(|f| f.take(limit as u64 + 1).read_to_end(&mut bytes))
        .map_err(|_| err)?;
    if bytes.len() > limit {
        return Err(if err == Failure::Read {
            Failure::Large
        } else {
            err
        });
    }
    Ok(Some(bytes))
}

fn decode(data: &str) -> Result<(&'static str, Vec<u8>), Failure> {
    if data.is_empty() {
        return Err(Failure::Data);
    }
    let encoded = TYPES
        .iter()
        .find_map(|(_, mime)| data.strip_prefix(&format!("data:{mime};base64,")))
        .unwrap_or(data);
    let bytes = decode_base64(encoded, LIMIT).map_err(|e| {
        if e == 413 {
            Failure::Large
        } else {
            Failure::Encoding
        }
    })?;
    let ext = extension(&bytes)
        .filter(|e| TYPES.iter().any(|(key, _)| key == e))
        .ok_or(Failure::Format)?;
    Ok((ext, bytes))
}
fn avatars(home: &Path, err: Failure) -> Result<Vec<(&'static str, PathBuf)>, Failure> {
    let dir = home.join("assets");
    match fs::symlink_metadata(&dir) {
        Ok(meta) if meta.is_dir() => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(vec![]),
        _ => return Err(err),
    }
    let mut files = vec![];
    for (ext, _) in TYPES {
        let path = dir.join(format!("avatar{ext}"));
        if regular(&path).map_err(|_| err)? {
            files.push((ext, path));
        }
    }
    Ok(files)
}
fn avatar(home: &Path) -> Reply {
    for (ext, path) in avatars(home, Failure::Read)? {
        let Some(bytes) = read(&path, LIMIT, Failure::Read)? else {
            continue;
        };
        if extension(&bytes) != Some(ext) {
            return Err(Failure::Format);
        }
        let mime = TYPES
            .iter()
            .find(|(e, _)| *e == ext)
            .ok_or(Failure::Format)?
            .1;
        return Ok(
            json!({"found":true,"mime":mime,"size":bytes.len(),"data":format!("data:{mime};base64,{}",encode_content_base64(&bytes))}),
        );
    }
    Ok(json!({"found":false}))
}

fn revisions(doc: &Value) -> Value {
    let mut out = json!({});
    for (key, v) in doc["_ui_meta_revisions"].as_object().into_iter().flatten() {
        if v.is_i64() || v.is_u64() {
            out[key] = json!(v.as_u64().unwrap_or(0));
        }
    }
    out
}
/// Use the same normalized revisions for a roster read and the editor.
pub fn presentation(document: &Value, home: &Path) -> Value {
    let mut row = json!({"ui_meta_revisions":revisions(document),"has_avatar":avatars(home,Failure::Read).is_ok_and(|v|!v.is_empty())});
    if document["ui_meta"]
        .as_object()
        .is_some_and(|m| !m.is_empty())
    {
        row["ui_meta"] = document["ui_meta"].clone();
    }
    row
}
// json.dumps defaults to escaped non-ASCII and a space after separators.
fn json_size(value: &Value) -> usize {
    fn spaces(v: &Value) -> usize {
        match v {
            Value::Array(a) => a.len().saturating_sub(1) + a.iter().map(spaces).sum::<usize>(),
            Value::Object(m) => {
                m.len() + m.len().saturating_sub(1) + m.values().map(spaces).sum::<usize>()
            }
            _ => 0,
        }
    }
    value
        .to_string()
        .chars()
        .map(|c| if c < '\u{7f}' { 1 } else { 6 * c.len_utf16() })
        .sum::<usize>()
        + spaces(value)
}
fn merge(
    doc: &mut Value,
    incoming: &Map<String, Value>,
    expected: &Value,
    applied: &mut Value,
) -> bool {
    applied["ui_meta"] = json!(false);
    let mut versions = revisions(doc);
    let mut touched = json!({});
    let mut conflicts = json!({});
    for key in incoming.keys() {
        let actual = versions[key].as_u64().unwrap_or(0);
        touched[key] = json!(actual);
        if !expected.is_null() && expected[key].as_u64() != Some(actual) {
            conflicts[key] = json!({"expected":expected[key],"actual":actual});
        }
    }
    if conflicts != json!({}) {
        applied["ui_meta_conflicts"] = conflicts;
        applied["ui_meta_revisions"] = touched;
        return false;
    }
    let mut current = doc["ui_meta"].as_object().cloned().unwrap_or_default();
    for (key, value) in incoming {
        let Some(next) = versions[key].as_u64().unwrap_or(0).checked_add(1) else {
            return false;
        };
        if value.is_null() {
            current.remove(key);
        } else {
            current.insert(key.clone(), value.clone());
        }
        versions[key] = json!(next);
        touched[key] = json!(next);
    }
    if current.is_empty() {
        if let Some(obj) = doc.as_object_mut() {
            obj.remove("ui_meta");
        }
    } else {
        doc["ui_meta"] = Value::Object(current);
    }
    doc["_ui_meta_revisions"] = versions;
    applied["ui_meta_revisions"] = touched;
    applied["ui_meta"] = json!(true);
    true
}

struct Editor<'a, P> {
    a: &'a AuthorityConnection,
    method: &'a str,
    b: Binding,
    host: &'a P,
}
impl<P: ProfileHost> Editor<'_, P> {
    fn current(&self) -> Result<(), Failure> {
        if self.host.binding(self.a, self.method)? != self.b {
            return Err(Failure::Denied);
        }
        if !fs::symlink_metadata(&self.b.home).is_ok_and(|m| m.is_dir()) {
            return Err(Failure::Missing);
        }
        Ok(())
    }
    fn publish(
        &self,
        path: &Path,
        data: &[u8],
        err: Failure,
        check: impl FnOnce() -> Result<(), Failure>,
    ) -> Result<(), Failure> {
        self.current()?;
        regular(path).map_err(|_| err)?;
        let (mut file, tmp) = mkstemp_beside(path, ".profile-", ".tmp").map_err(|_| err)?;
        let result = (|| {
            file.write_all(data)
                .and_then(|_| file.sync_all())
                .map_err(|_| err)?;
            drop(file);
            self.current()?;
            check()?;
            regular(path).map_err(|_| err)?;
            fs::rename(&tmp, path).map_err(|_| err)
        })();
        if result.is_err() {
            let _ = fs::remove_file(tmp);
        }
        result
    }
    fn set_avatar(&self, p: &Value) -> Reply {
        let home = &self.b.home;
        let clear = is_truthy_value(&p["clear"], false);
        let image = if clear {
            None
        } else {
            Some(decode(p["data"].as_str().unwrap_or_default())?)
        };
        let existing = avatars(home, Failure::Write)?;
        self.current()?;
        let mut size = 0;
        let mut keep = None;
        if let Some((ext, bytes)) = image {
            let dir = home.join("assets");
            if !dir.exists() {
                fs::create_dir(&dir).map_err(|_| Failure::Write)?;
            }
            let path = dir.join(format!("avatar{ext}"));
            self.publish(&path, &bytes, Failure::Write, || {
                avatars(home, Failure::Write).map(|_| ())
            })?;
            size = bytes.len();
            keep = Some(ext);
        }
        let mut removed = 0;
        for (ext, path) in existing {
            if Some(ext) != keep {
                self.current()?;
                fs::remove_file(path).map_err(|_| Failure::Write)?;
                removed += 1;
            }
        }
        let mut result = json!({"ok":true,"asset":"avatar","size":size});
        if clear {
            result["removed"] = json!(removed);
        }
        Ok(result)
    }
    fn document(&self, original: Option<&[u8]>) -> Reply {
        let Some(bytes) = original else {
            return Ok(json!({}));
        };
        let raw = std::str::from_utf8(bytes)
            .map_err(|_| Failure::Configure)?
            .trim_start_matches('\u{feff}');
        if raw.trim().is_empty() {
            return Ok(json!({}));
        }
        self.host
            .decode_yaml(raw)
            .ok()
            .filter(Value::is_object)
            .ok_or(Failure::Configure)
    }
    fn save_settings(&self, p: &Value, applied: &mut Value) -> Result<Option<String>, Failure> {
        let Some(settings) = self.host.settings(&self.b)? else {
            return Ok(None);
        };
        self.current()?;
        let home = &self.b.home;
        regular(&home.join("config.yaml")).map_err(|_| Failure::Configure)?;
        let (source, version) = read_versioned(home).map_err(|_| Failure::Configure)?;
        let old = config_backend::parse(&source).map_err(|_| Failure::Configure)?;
        let mut proposed = old.clone();
        let changes = settings.plan(p, &mut proposed);
        if changes.warning.is_some() {
            applied.as_object_mut().unwrap().remove("model");
        }
        if changes.sections.is_empty() {
            return Ok(changes.warning);
        }
        if proposed != old {
            if !self.host.approve_settings(&self.b, &old, &proposed) {
                return Err(Failure::Denied);
            }
            self.current()?;
            let receipt = update_config(home, version, |doc| {
                if *doc != old || self.current().is_err() {
                    return Err("stale profile".into());
                }
                *doc = proposed.clone();
                Ok(())
            })
            .map_err(|_| Failure::Configure)?;
            self.current()?;
            let (saved, actual) = read_versioned(home).map_err(|_| Failure::Configure)?;
            if actual != receipt.version
                || config_backend::parse(&saved).map_err(|_| Failure::Configure)? != proposed
            {
                return Err(Failure::Configure);
            }
        }
        for section in changes.sections {
            applied[section] = json!(true);
        }
        Ok(changes.warning)
    }
    fn configure(&self, p: &Value) -> Reply {
        if config_backend::user_config_ignored() {
            return Err(Failure::Configure);
        }
        let mut applied = json!({});
        for (field, section) in [
            ("model", "model"),
            ("provider", "model"),
            ("disabled_skills", "skills"),
            ("enabled_toolsets", "toolsets"),
            ("enabled_mcp_servers", "mcp_servers"),
        ] {
            if !p[field].is_null() {
                applied[section] = json!(false);
            }
        }
        let warning = if applied != json!({}) {
            self.save_settings(p, &mut applied)?
        } else {
            None
        };
        let path = self.b.home.join("profile.yaml");
        let ui = p["ui_meta"].as_object();
        let description = p["description"].as_str();
        if ui.is_some() || description.is_some() {
            let original = read(&path, DOCUMENT, Failure::Configure)?;
            let mut doc = self.document(original.as_deref())?;
            let mut changed = false;
            if let Some(map) = ui {
                applied["ui_meta"] = json!(false);
                if json_size(&p["ui_meta"]) <= 65536 {
                    changed = merge(
                        &mut doc,
                        map,
                        &p["ui_meta_expected_revisions"],
                        &mut applied,
                    );
                }
            }
            if let Some(desc) = description {
                doc["description"] = json!(desc.trim());
                doc["description_auto"] = json!(false);
                applied["description"] = json!(true);
                changed = true;
            }
            if changed {
                let text = self
                    .host
                    .encode_yaml(&doc)
                    .map_err(|_| Failure::Configure)?;
                if text.len() > DOCUMENT || self.document(Some(text.as_bytes()))? != doc {
                    return Err(Failure::Configure);
                }
                self.publish(&path, text.as_bytes(), Failure::Configure, || {
                    if read(&path, DOCUMENT, Failure::Configure)? != original {
                        return Err(Failure::Configure);
                    }
                    Ok(())
                })?;
            }
        }
        if let Some(soul) = p["soul"].as_str() {
            if soul.len() > DOCUMENT {
                applied["soul"] = json!(false);
            } else {
                self.publish(
                    &self.b.home.join("SOUL.md"),
                    soul.as_bytes(),
                    Failure::Configure,
                    || Ok(()),
                )?;
                applied["soul"] = json!(true);
            }
        }
        let ok = !applied
            .as_object()
            .into_iter()
            .flatten()
            .any(|(_, v)| v == false);
        let mut result = json!({"ok":ok,"applied":applied});
        if let Some(message) = warning {
            result["confirm_required"] = json!(true);
            result["confirm_message"] = json!(message);
        }
        Ok(result)
    }
    fn describe(&self) -> Reply {
        let inventory = self.host.inventory(&self.b)?;
        let cfg = &inventory.config;
        let raw = read(
            &self.b.home.join("profile.yaml"),
            DOCUMENT,
            Failure::Describe,
        )?;
        let doc = self.document(raw.as_deref()).unwrap_or_default();
        let bytes =
            read(&self.b.home.join("SOUL.md"), DOCUMENT, Failure::Describe)?.unwrap_or_default();
        let soul = String::from_utf8_lossy(&bytes);
        let disabled: BTreeSet<_> = cfg["skills"]["disabled"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_lowercase)
            .collect();
        let skills: Vec<_> = inventory
            .skills
            .iter()
            .map(|name| json!({"name":name,"enabled":!disabled.contains(&name.to_lowercase())}))
            .collect();
        let mut servers = vec![];
        for (name, item) in cfg["mcp_servers"]
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(_, v)| v.is_object())
        {
            let transport = if item["url"].as_str().is_some_and(|s| !s.is_empty()) {
                item["transport"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .unwrap_or("http")
            } else {
                "stdio"
            };
            servers.push(
                json!({"name":name,"enabled":mcp_server_enabled(item),"transport":transport}),
            );
        }
        servers.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
        let model = &cfg["model"];
        Ok(
            json!({"name":self.b.profile,"description":doc["description"].as_str().unwrap_or_default(),"soul":soul.trim_start_matches('\u{feff}'),
 "model":{"provider":model["provider"].as_str().unwrap_or_default(),"default":model["default"].as_str().unwrap_or_default()},
 "skills":skills,"mcp_servers":servers,"toolsets":inventory.toolsets,"toolsets_pinned":inventory.pinned}),
        )
    }
}
impl<H: Handler, P: ProfileHost> Handler for WithProfiles<'_, H, P> {
    super::method_ctx::mounted!(host);
    fn profile_editor(&mut self, a: &AuthorityConnection, m: &str, p: &Value) -> Reply {
        let cap = capability(m).ok_or(Failure::Unmounted)?;
        a.authorize("session:read", p)
            .and_then(|_| a.authorize(cap, p))
            .map_err(|_| Failure::Denied)?;
        let spec = v1(m).ok_or(Failure::Unmounted)?;
        spec.check_input(p).map_err(|_| Failure::Invalid)?;
        let name = p["name"].as_str().unwrap_or_default().trim();
        if name.is_empty() {
            return Err(Failure::Name);
        }
        if !valid_id(name) || name != a.profile() {
            return Err(Failure::Denied);
        }
        if matches!(m, GET | SET)
            && p["asset"]
                .as_str()
                .is_some_and(|s| !s.is_empty() && !s.trim().eq_ignore_ascii_case("avatar"))
        {
            return Err(Failure::Asset);
        }
        let b = self.profiles.binding(a, m)?;
        if b.profile != name
            || b.subject != a.subject()
            || !b.home.is_absolute()
            || (cap == "session:control" && !b.writable)
        {
            return Err(Failure::Denied);
        }
        let editor = Editor {
            a,
            method: m,
            b,
            host: &*self.profiles,
        };
        editor.current()?;
        let result = match m {
            GET => avatar(&editor.b.home)?,
            SET => editor.set_avatar(p)?,
            DESCRIBE => editor.describe()?,
            CONFIGURE => editor.configure(p)?,
            _ => return Err(Failure::Unmounted),
        };
        editor.current()?;
        spec.check_output(&result).map_err(|_| Failure::Invalid)?;
        Ok(result)
    }
}

use crate::hermes_cli::profile_provision::{
    provision_profile, valid_name, CreateOptions, ProfileCreateRequest, ProvisionHost, Source,
};

pub type CreateReply = Result<Value, CreateFailure>;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CreateFailure {
    Unmounted,
    Denied,
    Name,
    Invalid,
    Exists,
    SourceMissing,
    Unavailable,
    Uncertain,
}
impl CreateFailure {
    pub(super) fn frame(self, id: &Value) -> Value {
        let (code, reason, kind) = match self {
            Self::Unmounted => (-32601, "unknown_method", "NotImplementedError"),
            Self::Denied => (4001, "permission_denied", "PermissionError"),
            Self::Name => (4061, "name_required", "ValueError"),
            Self::Invalid => (4062, "invalid_create_request", "ValueError"),
            Self::Exists => (4062, "profile_exists", "FileExistsError"),
            Self::SourceMissing => (4062, "source_unavailable", "FileNotFoundError"),
            Self::Unavailable => (4064, "profile_unavailable", "RuntimeError"),
            Self::Uncertain => (5062, "creation_uncertain", "RuntimeError"),
        };
        let mut frame = super::rpc_dispatch::error(id, code, reason);
        frame["error"]["data"]["type"] = json!(kind);
        frame["error"]["data"]["message_parts"] = json!([reason]);
        frame
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct CreationScope {
    pub subject: String,
    pub profile: String,
    pub root: PathBuf,
    pub generation: u64,
    pub local: bool,
}
pub struct CreationSource {
    pub name: String,
    pub config: Value,
    pub installed_skills: Vec<String>,
    pub served: Vec<String>,
    pub channel_ids: Vec<String>,
}
#[derive(Clone, Copy)]
pub enum PublishFailure {
    Exists,
    Uncertain,
}

/// The owner pins the directory and source under a lease. Authorize both the
/// destination and any named source. Publish only public settings, atomically,
/// without replacing entries or following symlinks. Exists guarantees no write.
pub trait CreationHost {
    fn scope(&self, a: &AuthorityConnection) -> Result<CreationScope, CreateFailure>;
    fn source(&self, b: &CreationScope, name: &str) -> Result<CreationSource, CreateFailure>;
    fn authorized(&self, b: &CreationScope, options: &CreateOptions) -> bool;
    fn model_available(&self, b: &CreationScope, provider: &str, model: &str) -> bool;
    fn publish(
        &mut self,
        b: &CreationScope,
        path: &Path,
        plan: &Value,
    ) -> Result<(), PublishFailure>;
    fn alias(
        &mut self,
        b: &CreationScope,
        name: &str,
    ) -> Result<(Option<PathBuf>, Option<String>), &'static str>;
}
pub struct WithCreation<'a, H, O> {
    pub host: &'a mut H,
    pub owner: &'a mut O,
}
struct Publishing<'a, O> {
    scope: &'a CreationScope,
    actor: &'a AuthorityConnection,
    owner: &'a mut O,
    options: &'a CreateOptions,
    failure: Option<CreateFailure>,
}
impl<O: CreationHost> Publishing<'_, O> {
    fn current(&self) -> bool {
        !config_backend::user_config_ignored()
            && self.owner.scope(self.actor).as_ref() == Ok(self.scope)
            && self.owner.authorized(self.scope, self.options)
    }
}
impl<O: CreationHost> ProvisionHost for Publishing<'_, O> {
    fn authorized(&self, _: &ProfileCreateRequest) -> bool {
        self.current()
    }
    fn model_available(&self, provider: &str, model: &str) -> bool {
        self.owner.model_available(self.scope, provider, model)
    }
    fn publish_new(&mut self, path: &Path, plan: &Value) -> Result<(), &'static str> {
        if !self.current()
            || path
                != self
                    .scope
                    .root
                    .join("profiles")
                    .join(&self.options.request.name)
        {
            self.failure = Some(CreateFailure::Denied);
            return Err("creation denied");
        }
        let mut payload = plan.clone();
        payload["soul"] = json!(self.options.soul);
        self.owner.publish(self.scope, path, &payload).map_err(|e| {
            self.failure = Some(match e {
                PublishFailure::Exists => CreateFailure::Exists,
                PublishFailure::Uncertain => CreateFailure::Uncertain,
            });
            "publication failed"
        })
    }
    fn alias(&mut self, name: &str) -> Result<(Option<PathBuf>, Option<String>), &'static str> {
        if !self.current() {
            return Err("scope changed");
        }
        self.owner.alias(self.scope, name)
    }
}

impl<H: Handler, O: CreationHost> Handler for WithCreation<'_, H, O> {
    super::method_ctx::mounted!(host);
    fn create_profile(&mut self, a: &AuthorityConnection, p: &Value) -> CreateReply {
        use CreateFailure::*;
        for cap in ["session:read", "session:create", "session:control"] {
            a.authorize(cap, p).map_err(|_| Denied)?;
        }
        let spec = v1("profiles.create").ok_or(Unmounted)?;
        spec.check_input(p).map_err(|_| Invalid)?;
        if p["name"].as_str().is_none_or(|s| s.trim().is_empty()) {
            return Err(Name);
        }
        let options = CreateOptions::from_params(p).map_err(|_| Invalid)?;
        let req = &options.request;
        let scope = self.owner.scope(a)?;
        if !scope.local
            || scope.subject != a.subject()
            || scope.profile != a.profile()
            || !valid_name(&scope.profile)
            || !scope.root.is_absolute()
            || config_backend::user_config_ignored()
            || !self.owner.authorized(&scope, &options)
        {
            return Err(Denied);
        }
        let label = req.clone_from.as_deref().unwrap_or(&scope.profile);
        let snapshot = self.owner.source(&scope, label)?;
        if snapshot.name != label || snapshot.channel_ids.iter().any(|s| !valid_name(s)) {
            return Err(Unavailable);
        }
        let channels: Vec<_> = snapshot.channel_ids.iter().map(String::as_str).collect();
        let source = Source {
            launch: &scope.profile,
            config: &snapshot.config,
            installed_skills: &snapshot.installed_skills,
            served: &snapshot.served,
            channel_ids: &channels,
        };
        let mut host = Publishing {
            scope: &scope,
            actor: a,
            owner: self.owner,
            options: &options,
            failure: None,
        };
        let made = provision_profile(&mut host, &scope.root, req, &source).map_err(|_| {
            host.failure
                .unwrap_or_else(|| if host.current() { Invalid } else { Denied })
        })?;
        if !host.current() {
            return Err(Uncertain);
        }
        let receipt = made.to_wire();
        let mut value = json!({"ok":true,"name":req.name,"path":receipt["path"],"model_set":!req.model.is_empty(),
            "soul_written":options.soul.is_some(),"mirrored":receipt["mirrored"],"warnings":receipt["warnings"]});
        if options.report {
            value["receipt"] = receipt;
        }
        spec.check_output(&value).map_err(|_| Uncertain)?;
        Ok(value)
    }
}

use super::profile_roster_cache::{Reader, RosterCache};
use crate::{
    gateway::{
        session_controls::{denied, invalid, ControlResult},
        session_group_controls,
    },
    hermes_cli::{
        isolated_scope::scope_to_launch_profile,
        profiles::{get_profile_dir, list_profile_names},
    },
    persistence::sqlite::conversation::sessions::roster,
};

/// The host holds a lease on the homes for the duration of the call and
/// advances generation on every change of reader privileges or installation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RosterScope {
    pub subject: String,
    pub profile: String,
    pub generation: u64,
    pub root: PathBuf,
    pub discover: bool,
    /// Only an authenticated sibling route grants access to its sessions.
    pub routes: BTreeSet<String>,
    pub install_id: String,
    pub machine_name: String,
    pub bot_mode_protocol: bool,
}

#[derive(Default)]
pub struct RosterDetails {
    pub provider: Option<String>,
    pub model: Option<String>,
    pub bot_title: String,
    pub skill_count: u64,
}

pub trait RosterHost {
    fn roster_scope(&self, a: &AuthorityConnection) -> ControlResult<RosterScope>;
    fn decode_profile(&self, text: &str) -> Option<Value>;
    /// Return the last known inventory. Do not scan skills during a poll.
    fn launch_details(&self, scope: &RosterScope) -> RosterDetails;
}

pub struct WithRoster<'a, H, O> {
    pub host: &'a mut H,
    pub owner: &'a O,
    pub cache: &'a mut RosterCache,
}

fn public_meta(doc: &Value) -> Value {
    let names: Vec<_> = doc["previous_names"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|s| valid_id(s))
        .collect();
    let mut fields = json!({"ui_meta_revisions":revisions(doc),
        "previous_names":names,
        "description":doc["description"].as_str().unwrap_or_default().trim(),
        "display_name":doc["display_name"].as_str().unwrap_or_default()});
    if doc["ui_meta"].as_object().is_some_and(|m| !m.is_empty()) {
        fields["ui_meta"] = doc["ui_meta"].clone();
    }
    fields
}

fn roster_sessions(home: &Path, reader: &Reader) -> Option<Value> {
    let db = home.join("state.db");
    if !regular(&db).ok()? {
        return None;
    }
    for sidecar in ["state.db-wal", "state.db-shm", "state.db-journal"] {
        regular(&home.join(sidecar)).ok()?;
    }
    roster::read(&db, (!reader.operator).then_some(reader.subject.as_str())).ok()
}

fn directory(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.is_dir())
}
impl<H, O: RosterHost> WithRoster<'_, H, O> {
    fn list(&mut self, a: &AuthorityConnection, p: &Value) -> ControlResult {
        const METHOD: &str = "profiles.list";
        session_group_controls::validate(a, METHOD, p)?;
        let spec = v1(METHOD).ok_or_else(invalid)?;
        spec.check_input(p).map_err(|_| invalid())?;
        let include = p["include_sessions"].as_bool().unwrap_or(true);
        let scope = self.owner.roster_scope(a)?;
        let root = &scope.root;
        if config_backend::user_config_ignored()
            || scope.subject != a.subject()
            || scope.profile != a.profile()
            || !valid_id(&scope.profile)
            || !root.is_absolute()
            || !directory(root)
            || fs::canonicalize(root).as_ref().ok() != Some(root)
        {
            return Err(denied());
        }
        let profiles = root.join("profiles");
        let named = directory(&profiles);
        if scope.profile != "default" && !named {
            return Err(denied());
        }
        let mut names = vec![scope.profile.clone()];
        if scope.discover && named {
            names.extend(list_profile_names(root).unwrap_or_default());
        }
        names.extend(scope.routes.iter().cloned());
        let names = scope_to_launch_profile(names, String::as_str);
        if !names.contains(&scope.profile) {
            return Err(denied());
        }
        let mut seen = BTreeSet::new();
        let mut rows = Vec::new();
        for name in names {
            if !valid_id(&name) || !seen.insert(name.clone()) || (!named && name != "default") {
                continue;
            }
            let home = get_profile_dir(root, &name).map_err(|_| denied())?;
            let launch = name == scope.profile;
            if !directory(&home)
                || fs::canonicalize(&home).as_ref().ok() != Some(&home)
                || !crate::hermes_cli::profiles::profile_exists(root, &name)
            {
                if launch {
                    return Err(denied());
                }
                continue;
            }
            let reader = Reader {
                subject: scope.subject.clone(),
                profile: name.clone(),
                generation: scope.generation,
                operator: launch && a.allows("session:operator"),
            };
            let meta = self
                .cache
                .metadata(&home, &reader, || {
                    let bytes =
                        read(&home.join("profile.yaml"), DOCUMENT, Failure::Read).ok()??;
                    let text = std::str::from_utf8(&bytes)
                        .ok()?
                        .trim_start_matches('\u{feff}');
                    let doc = self.owner.decode_profile(text)?;
                    doc.is_object().then(|| public_meta(&doc))
                })
                .unwrap_or_else(|| public_meta(&Value::Null));
            let details = if launch {
                self.owner.launch_details(&scope)
            } else {
                RosterDetails::default()
            };
            let mut row = json!({"name":name,"is_default":name=="default","path":home.to_string_lossy(),
                "model":details.model,"provider":details.provider,"skill_count":details.skill_count,
                "has_avatar":avatars(&home,Failure::Read).is_ok_and(|v|!v.is_empty())});
            let object = row.as_object_mut().expect("profile object");
            object.extend(meta.as_object().expect("metadata").clone());
            if launch
                && name == "default"
                && details.bot_title.trim().is_empty()
                && object["display_name"]
                    .as_str()
                    .is_some_and(|s| s.trim().is_empty())
                && !scope.machine_name.trim().is_empty()
            {
                object.insert("display_name".into(), json!(scope.machine_name));
                object.insert("display_name_from_machine".into(), json!(true));
            }
            if include && (launch || scope.routes.contains(&name)) {
                let fields=self.cache.sessions(&home,&reader,||roster_sessions(&home,&reader))
                    .unwrap_or_else(||json!({"last_session":null,"canonical_session":null,"worker_session":null}));
                object.extend(fields.as_object().ok_or_else(invalid)?.clone());
            }
            rows.push(row);
        }
        if self.owner.roster_scope(a)? != scope || config_backend::user_config_ignored() {
            return Err(denied());
        }
        let value = json!({"profiles":rows,"install_id":scope.install_id,"bot_mode_protocol":scope.bot_mode_protocol});
        spec.check_output(&value).map_err(|_| invalid())?;
        Ok(value)
    }
}

impl<H: Handler, O: RosterHost> Handler for WithRoster<'_, H, O> {
    super::method_ctx::mounted!(host);
    fn call(&mut self, a: &AuthorityConnection, m: &str, p: &Value) -> ControlResult {
        if m == "profiles.list" {
            self.list(a, p)
        } else {
            self.host.call(a, m, p)
        }
    }
}
