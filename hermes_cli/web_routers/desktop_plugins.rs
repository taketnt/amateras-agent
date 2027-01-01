use crate::hermes_cli::web_server::{Kind, Param, Route};
pub const ROUTER: &[Route] = &[
    Route::new(
        "GET",
        "/api/desktop-plugins/root",
        "desktop_plugins_root_route",
    )
    .router("desktop_plugins")
    .surface("desktop_plugins"),
    Route::new(
        "POST",
        "/api/desktop-plugins/reconcile",
        "reconcile_desktop_plugins",
    )
    .router("desktop_plugins")
    .surface("desktop_plugins"),
    Route::new(
        "POST",
        "/api/desktop-plugins/adopt",
        "adopt_desktop_plugin_half",
    )
    .router("desktop_plugins")
    .surface("desktop_plugins")
    .body("AdoptDesktopHalf", true),
    Route::new("GET", "/api/desktop-plugins/list", "list_desktop_plugins")
        .router("desktop_plugins")
        .surface("desktop_plugins")
        .params(&[Param::new("path", Kind::Str, true)]),
    Route::new(
        "GET",
        "/api/desktop-plugins/read",
        "read_desktop_plugin_file",
    )
    .router("desktop_plugins")
    .surface("desktop_plugins")
    .params(&[Param::new("path", Kind::Str, true)]),
];

pub const PLUGIN_SOURCE_MAX_BYTES: usize = 16 * 1024 * 1024;

use crate::hermes_cli::{
    dashboard_auth::base::Source,
    desktop_plugin_halves::{directory, regular, DesktopProfiles, INSTALL_ORIGIN, PACKAGE_MARKER},
    desktop_plugin_install::checked_name,
    web_deps::{Host, Invocation},
};
use serde_json::{json, Value};
use std::{
    fs, io,
    path::{Component, Path, PathBuf},
};

type Response = Result<Value, u16>;

impl DesktopProfiles {
    fn folder(&self, raw: &str, read: bool) -> Result<PathBuf, u16> {
        let path = Path::new(raw);
        let mut parts = path
            .strip_prefix(self.root())
            .map_err(|_| 404u16)?
            .components();
        let mut target = self.root().to_path_buf();
        match parts.next() {
            Some(Component::Normal(s)) => {
                let name = s.to_str().ok_or(404u16)?;
                if checked_name(name) != Ok(name) {
                    return Err(404);
                }
                target.push(s);
            }
            None if !read => {}
            _ => return Err(404),
        }
        if read {
            let Some(Component::Normal(file)) = parts.next() else {
                return Err(404);
            };
            if !matches!(
                file.to_str(),
                Some("plugin.js" | PACKAGE_MARKER | INSTALL_ORIGIN)
            ) {
                return Err(404);
            }
        }
        if parts.next().is_some()
            || directory(&target).ok().as_ref() != Some(&target)
            || super::files::blocked(&target)
        {
            return Err(404);
        }
        Ok(target)
    }
    fn list_entries(&self, raw: &str) -> Response {
        let folder = self.folder(raw, false)?;
        let mut entries = Vec::new();
        for child in fs::read_dir(&folder).map_err(|_| 404u16)? {
            let child = child.map_err(|_| 404u16)?;
            let name = child.file_name().into_string().map_err(|_| 404u16)?;
            if name == ".amateras-desktop-writer" {
                continue;
            }
            if entries.len() >= 16384 {
                return Err(413);
            }
            let dir = child.file_type().map_err(|_| 404u16)?.is_dir();
            entries.push(json!({"name":name,"path":child.path(),"isDirectory":dir}));
        }
        entries.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
        Ok(json!({"entries":entries}))
    }
    fn read_entry(&self, raw: &str) -> Response {
        let folder = self.folder(raw, true)?;
        let path = folder.join(Path::new(raw).file_name().ok_or(404u16)?);
        let meta = path.symlink_metadata().map_err(|_| 404u16)?;
        if !meta.is_file() || super::files::blocked(&path) {
            return Err(404);
        }
        if meta.len() > PLUGIN_SOURCE_MAX_BYTES as u64 {
            return Err(413);
        }
        let (data, _) = regular(&path, PLUGIN_SOURCE_MAX_BYTES as u64).map_err(|_| 404u16)?;
        let text = String::from_utf8_lossy(data.strip_prefix(&[239, 187, 191]).unwrap_or(&data));
        Ok(json!({"path":path,"byteSize":data.len(),"text":text,"truncated":false}))
    }
}

// Even the root lookup can publish files from another profile. Require
// an unscoped local owner on all five operations, including direct calls.
impl Host for DesktopProfiles {
    fn authorize(&self, call: &Invocation<'_>) -> bool {
        call.request.route.router == "desktop_plugins"
            && !call.request.query.contains_key("profile")
            && call.principal.is_some_and(|p| {
                p.valid()
                    && p.local_owner
                    && p.profile.is_none()
                    && matches!(p.source, Source::Session | Source::Bearer | Source::Native)
            })
    }
    fn invoke(&self, call: Invocation<'_>) -> Response {
        if !self.authorize(&call) {
            return Err(403);
        }
        let args = call.arguments()?;
        match call.request.route.operation {
            "desktop_plugins_root_route" => {
                self.reconcile().map_err(|_| 503u16)?;
                Ok(json!({"root":self.root()}))
            }
            "reconcile_desktop_plugins" => self.reconcile().map_err(|_| 503u16),
            "adopt_desktop_plugin_half" => {
                let body = call.json.ok_or(422u16)?;
                self.adopt(
                    body["profile"].as_str().ok_or(422u16)?,
                    body["name"].as_str().ok_or(422u16)?,
                )
                .map_err(|err| {
                    if err.kind() == io::ErrorKind::NotFound {
                        404
                    } else {
                        422
                    }
                })
            }
            "list_desktop_plugins" => self.list_entries(args["path"].as_str().ok_or(422u16)?),
            "read_desktop_plugin_file" => self.read_entry(args["path"].as_str().ok_or(422u16)?),
            _ => Err(404),
        }
    }
}
