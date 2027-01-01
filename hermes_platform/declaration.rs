use super::resolver::app::{AppDef, AppLocation};
use serde_json::Value;
use std::collections::BTreeMap;
pub type DeclarationError = &'static str;
type Result<T> = std::result::Result<T, DeclarationError>;
#[derive(Clone, Default)]
pub struct AppSpec {
    pub per_os: BTreeMap<String, AppDef>,
}
impl AppSpec {
    pub fn for_os(&self, os: &str) -> Option<&AppDef> {
        self.per_os.get(os)
    }
}
#[derive(Clone, Default)]
pub struct RequiresSpec {
    pub app: bool,
    pub min_version: Option<String>,
    pub gpu: Option<String>,
}
#[derive(Clone)]
pub struct Declaration {
    pub name: String,
    pub app: Option<AppSpec>,
    pub requires: RequiresSpec,
}
impl Declaration {
    pub fn app_for(&self, os: &str) -> Option<&AppDef> {
        self.app.as_ref()?.for_os(os)
    }
    pub fn requires_app(&self) -> bool {
        self.requires.app
    }
    pub fn min_version(&self) -> Option<&str> {
        self.requires.min_version.as_deref()
    }
    pub fn required_gpu(&self) -> Option<&str> {
        self.requires.gpu.as_deref()
    }
}
pub fn gpu_label(gpu: Option<&str>) -> &'static str {
    if gpu == Some("nvidia") {
        "an NVIDIA GPU"
    } else {
        "a supported GPU"
    }
}
pub fn location_is_rooted(path: &str, os: &str) -> bool {
    if path.split(['/', '\\']).any(|s| s == "..") || path.contains("://") || path.contains('\0') {
        return false;
    }
    if path.starts_with(['~', '$', '%']) {
        return true;
    }
    if os != "win32" {
        return path.starts_with('/');
    }
    let b = path.as_bytes();
    b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && matches!(b[2], b'/' | b'\\')
}
fn relative(s: &str, dirs: bool) -> bool {
    !s.is_empty()
        && !s.contains([':', '\0'])
        && (dirs || !s.contains(['/', '\\']))
        && s.split(['/', '\\']).all(|p| !p.is_empty() && p != "..")
}
pub fn valid_key(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
}
pub fn valid_endpoint(s: &str) -> bool {
    s.starts_with('/')
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.-~/".contains(&b))
        && !s.split('/').any(|v| v == "..")
}
fn location(v: &Value, os: &str, presence: &str) -> Result<AppLocation> {
    if let Some(s) = v.as_str() {
        let s = s.trim();
        if !location_is_rooted(s, os) || s.contains("**") {
            return Err("invalid app path");
        }
        return Ok(AppLocation {
            kind: "path".into(),
            value: s.into(),
            file: String::new(),
        });
    }
    let kind = v["kind"].as_str().ok_or("missing location kind")?;
    let key = match (kind, os, presence) {
        ("command", _, "executable")
        | ("app_bundle", "darwin", "bundle")
        | ("snap", "linux", "executable") => "name",
        ("flatpak", "linux", "executable") => "app_id",
        ("uninstall_registry", "win32", "executable") => "display_name_prefix",
        _ => return Err("unsupported app location"),
    };
    let value = v[key].as_str().unwrap_or("").trim();
    let file = v["file"].as_str().unwrap_or("").trim();
    if !relative(value, false) || (kind == "uninstall_registry" && !relative(file, true)) {
        return Err("invalid app name or relative file");
    }
    Ok(AppLocation {
        kind: kind.into(),
        value: value.into(),
        file: file.into(),
    })
}
fn field<'a>(v: &'a Value, k: &str, default: &'a str) -> Result<&'a str> {
    if v[k].is_null() || v[k] == "" {
        return Ok(default);
    }
    v[k].as_str().ok_or("expected string")
}
fn parse_os(name: &str, os: &str, v: &Value) -> Result<AppDef> {
    if !matches!(os, "win32" | "linux" | "darwin") {
        return Err("invalid OS family");
    }
    let presence = v["presence"].as_str().ok_or("missing presence")?;
    if !matches!(presence, "bundle" | "executable") {
        return Err("invalid presence");
    }
    let locations = match &v["location"] {
        Value::String(_) => vec![location(&v["location"], os, presence)?],
        Value::Array(a) if !a.is_empty() => a
            .iter()
            .map(|l| location(l, os, presence))
            .collect::<Result<Vec<_>>>()?,
        _ => return Err("missing location"),
    };
    let ver = &v["version"];
    let live = &v["liveness"];
    if [ver, live].iter().any(|x| !x.is_null() && !x.is_object()) {
        return Err("version and liveness require objects");
    }
    let version_kind = field(ver, "kind", "none")?;
    let arg = field(ver, "display_name_prefix", "")?;
    match (version_kind, os) {
        ("none", _) | ("pe_resource", "win32") | ("plist", "darwin") => (),
        ("uninstall_registry", "win32") if !arg.is_empty() => (),
        _ => return Err("unsupported version source"),
    }
    let liveness_kind = field(live, "kind", "none")?;
    let path = field(live, "path", "")?.trim();
    if liveness_kind != "none" && (liveness_kind != "server_json" || !location_is_rooted(path, os))
    {
        return Err("invalid liveness source");
    }
    let endpoint = field(live, "endpoint_path", "/mcp")?;
    let pid = field(live, "pid_key", "pid")?;
    let url = field(live, "url_key", "http")?;
    let token = field(live, "token_key", "token")?;
    if !valid_endpoint(endpoint) || ![pid, url, token].into_iter().all(valid_key) {
        return Err("invalid endpoint or key");
    }
    Ok(AppDef {
        app_id: name.into(),
        os_family: os.into(),
        presence: presence.into(),
        locations,
        version_kind: version_kind.into(),
        version_arg: arg.into(),
        liveness_kind: liveness_kind.into(),
        liveness_path: path.into(),
        liveness_pid_key: pid.into(),
        liveness_url_key: url.into(),
        liveness_token_key: token.into(),
        endpoint_path: endpoint.into(),
    })
}
pub fn parse_app(raw: &Value, name: &str) -> Result<Option<AppSpec>> {
    if raw.is_null() {
        return Ok(None);
    }
    let mut app = AppSpec::default();
    for (os, v) in raw
        .as_object()
        .filter(|o| !o.is_empty())
        .ok_or("empty or invalid app")?
    {
        app.per_os.insert(os.clone(), parse_os(name, os, v)?);
    }
    Ok(Some(app))
}
pub fn parse_requires(raw: &Value, spec: Option<&AppSpec>) -> Result<RequiresSpec> {
    if raw.is_null() {
        return Ok(Default::default());
    }
    if raw
        .as_object()
        .ok_or("invalid requirements")?
        .keys()
        .any(|s| !matches!(s.as_str(), "gpu" | "app" | "min_version"))
    {
        return Err("unknown requirement");
    }
    if !raw["gpu"].is_null() && raw["gpu"] != "nvidia" {
        return Err("unsupported gpu");
    }
    let app = raw
        .get("app")
        .map_or(Ok(false), |v| v.as_bool().ok_or("expected boolean"))?;
    if app && spec.is_none() {
        return Err("missing app definition");
    }
    if !raw["min_version"].is_null() {
        let min = raw["min_version"]
            .as_str()
            .ok_or("invalid minimum version")?;
        if !app
            || min
                .split('.')
                .any(|x| x.is_empty() || !x.bytes().all(|b| b.is_ascii_digit()))
        {
            return Err("minimum requires app and numeric version");
        }
        let s = spec.ok_or("missing app")?;
        if s.per_os
            .iter()
            .any(|(k, v)| v.version_kind == "none" && (k != "linux" || s.per_os.len() == 1))
        {
            return Err("version source required");
        }
    }
    Ok(RequiresSpec {
        app,
        min_version: raw["min_version"].as_str().map(String::from),
        gpu: raw["gpu"].as_str().map(String::from),
    })
}
pub fn parse_declaration(name: &str, app: &Value, requires: &Value) -> Result<Declaration> {
    let app = parse_app(app, name)?;
    let requires = parse_requires(requires, app.as_ref())?;
    Ok(Declaration {
        name: name.into(),
        app,
        requires,
    })
}
#[derive(Default)]
pub struct Registry {
    entries: BTreeMap<String, Declaration>,
    revision: u64,
    pub on_change: Option<fn()>,
}
impl Registry {
    pub fn revision(&self) -> u64 {
        self.revision
    }
    fn changed(&mut self) {
        self.revision = self.revision.wrapping_add(1);
        if let Some(f) = self.on_change {
            f();
        }
    }
    pub fn register(&mut self, name: &str, d: Declaration) {
        self.entries.insert(name.into(), d);
        self.changed();
    }
    pub fn lookup(&self, name: &str) -> Option<&Declaration> {
        self.entries.get(name)
    }
    pub fn unregister(&mut self, name: &str) {
        self.entries.remove(name);
        self.changed();
    }
    pub fn clear(&mut self) {
        self.entries.clear();
        self.changed();
    }
}
crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    RequiresSpec {
        app => false,
        min_version => null,
        gpu => null,
    }
}

crate::native::patterns::compiled!(VERSION_PATTERN, r#"\A(?:^\d+(\.\d+)*$)\z"#);

crate::native::patterns::compiled!(ENDPOINT_PATH_PATTERN, r#"\A(?:/[A-Za-z0-9._~/-]*)\z"#);

crate::native::patterns::compiled!(KEY_NAME_PATTERN, r#"\A(?:[A-Za-z0-9_.-]+)\z"#);

crate::native::inputs::fields! {
    @module runtime_inputs;
    Raw {
        app => false,
        file => "",
        gpu,
        kind,
        liveness,
        location,
        min_version,
        presence,
        version,
    }
}

crate::native::inputs::required! {
    Raw {
        kind,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Liveness {
        endpoint_path || "/mcp",
        kind => "none",
        path || "",
        pid_key || "pid",
        url_key || "http",
    }
    Version {
        display_name_prefix || "",
        kind => "none",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn rejects_unscoped_locations() {
        for p in ["~/../app", "https://abc", "./app", "/a/**/bin"] {
            assert!(parse_app(
                &json!({"linux":{"presence":"executable","location":p}}),
                "x"
            )
            .is_err());
        }
        assert!(!valid_endpoint("/mcp?x"));
        assert!(!valid_endpoint("/a/../b"));
    }
}
