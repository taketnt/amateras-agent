//! Profile editor RPCs. The serving host supplies a leased profile directory,
//! a lossless profile document codec and the effective capability inventory.
use super::{contracts::registry::v1, method_ctx::Handler};
use crate::{
    gateway::{
        hosted_room_attachments::encode_content_base64, session_controls::AuthorityConnection,
    },
    hermes_cli::{
        profiles::valid_id,
        web_routers::chat_image_decode::{decode_base64, extension},
    },
    tools::mcp::models::mcp_server_enabled,
    utils::{env::is_truthy_value, files::mkstemp_beside},
};
use serde_json::{json, Map, Value};
use std::{
    collections::BTreeSet,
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
    fn decode_yaml(&self, text: &str) -> Reply;
    fn encode_yaml(&self, document: &Value) -> Result<String, Failure>;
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
    fn configure(&self, p: &Value) -> Reply {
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
        Ok(json!({"ok":ok,"applied":applied}))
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
