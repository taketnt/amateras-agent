use crate::hermes_cli::web_server::{Kind, Param, Route};
pub const ROUTER: &[Route] = &[
    Route::new("GET", "/api/pairing", "list_pairing")
        .router("ops")
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("POST", "/api/pairing/approve", "approve_pairing")
        .router("ops")
        .body("PairingApprove", true),
    Route::new("POST", "/api/pairing/revoke", "revoke_pairing")
        .router("ops")
        .body("PairingRevoke", true),
    Route::new(
        "POST",
        "/api/pairing/clear-pending",
        "clear_pending_pairing",
    )
    .router("ops")
    .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("GET", "/api/webhooks", "list_webhooks")
        .router("ops")
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("POST", "/api/webhooks/enable", "enable_webhooks")
        .router("ops")
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("POST", "/api/webhooks", "create_webhook")
        .router("ops")
        .body("WebhookCreate", true)
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("DELETE", "/api/webhooks/{name}", "delete_webhook")
        .router("ops")
        .params(&[
            Param::new("name", Kind::Str, true),
            Param::new("profile", Kind::Str, false),
        ]),
    Route::new("PUT", "/api/webhooks/{name}/enabled", "set_webhook_enabled")
        .router("ops")
        .body("WebhookEnabledToggle", true)
        .params(&[
            Param::new("name", Kind::Str, true),
            Param::new("profile", Kind::Str, false),
        ]),
    Route::new("POST", "/api/gateway/start", "start_gateway")
        .router("ops")
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("POST", "/api/gateway/stop", "stop_gateway")
        .router("ops")
        .params(&[
            Param::new("profile", Kind::Str, false),
            Param::new("interrupt", Kind::Bool, false).fallback("false"),
        ]),
    Route::new("GET", "/api/credentials/pool", "list_credential_pool")
        .router("ops")
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("POST", "/api/credentials/pool", "add_credential_pool_entry")
        .router("ops")
        .body("CredentialPoolAdd", true)
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new(
        "DELETE",
        "/api/credentials/pool/{provider}/{index}",
        "remove_credential_pool_entry",
    )
    .router("ops")
    .params(&[
        Param::new("provider", Kind::Str, true),
        Param::new("index", Kind::Int, true),
        Param::new("profile", Kind::Str, false),
    ]),
    Route::new("GET", "/api/memory", "get_memory_status")
        .router("ops")
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("PUT", "/api/memory/provider", "set_memory_provider")
        .router("ops")
        .body("MemoryProviderSelect", true)
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("POST", "/api/memory/reset", "reset_memory")
        .router("ops")
        .body("MemoryReset", true)
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("POST", "/api/ops/doctor", "run_doctor")
        .router("ops")
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("POST", "/api/ops/security-audit", "run_security_audit")
        .router("ops")
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("POST", "/api/ops/backup", "run_backup")
        .router("ops")
        .body("BackupRequest", true)
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new(
        "GET",
        "/api/ops/backup/download",
        "download_dashboard_backup",
    )
    .router("ops")
    .params(&[
        Param::new("archive", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
    ]),
    Route::new("POST", "/api/ops/import", "run_import")
        .router("ops")
        .body("ImportRequest", true)
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("POST", "/api/ops/import-upload", "run_import_upload")
        .router("ops")
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("GET", "/api/ops/hooks", "list_hooks")
        .router("ops")
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("POST", "/api/ops/hooks", "create_hook")
        .router("ops")
        .body("HookCreate", true)
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("DELETE", "/api/ops/hooks", "delete_hook")
        .router("ops")
        .body("HookDelete", true)
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("GET", "/api/ops/checkpoints", "list_checkpoints")
        .router("ops")
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("POST", "/api/ops/checkpoints/prune", "prune_checkpoints")
        .router("ops")
        .params(&[Param::new("profile", Kind::Str, false)]),
];

crate::hermes_cli::config::readers! {
    Cfg {
        memory,
        hooks,
    }
}

pub fn matches_form_true(value: &str) -> bool {
    matches!(value, "1" | "true" | "on" | "yes")
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Route {
        created_at,
        deliver => "log",
        deliver_only,
        description => "",
        enabled => true,
        events || [],
        prompt => "",
        script => "",
        skills || [],
    }
}

crate::native::inputs::required! {
    Cfg {
        memory,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cfg {
        hooks,
        memory,
    }
    Form {
        file,
        force || "",
        request_key,
    }
    Mem {
        provider,
    }
    Started {
        replayed,
    }
}

crate::native::inputs::edits! {
    Cfg {
        pop_hooks remove ["hooks"] => null,
    }
}

crate::native::inputs::assign! {
    Cfg {
        set_memory ["memory"] => {},
    }
    NewEntry {
        set_matcher ["matcher"],
        set_timeout ["timeout"],
    }
    Response {
        set_archive ["archive"],
    }
    Route {
        set_deliver_extra ["deliver_extra"],
        set_deliver_only ["deliver_only"] => true,
        set_script ["script"],
    }
}

crate::native::inputs::checks! {
    Started {
        has_replayed ["replayed"] truthy,
    }
}

crate::native::inputs::normalized! {
    Form {
        force_strip_lower ["force"] trim_lower true true => "",
    }
}

use super::_common::{edit_settings, section, settings_owner, ProfileSettings};
use crate::{
    approval::write_approval::{pending_count, MEMORY},
    hermes_cli::{
        web_deps::{Host, Invocation},
        web_server_memory::{discover_statuses, normalize_provider, ProviderInfo},
        web_server_sessions::Response as Reply,
    },
};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
};

const MEMORY_FILES: [(&str, &str); 2] = [("MEMORY.md", "memory"), ("USER.md", "user")];
fn reset_target(raw: &str) -> Result<String, u16> {
    let target = if raw.is_empty() {
        "all".into()
    } else {
        raw.trim().to_ascii_lowercase()
    };
    if matches!(target.as_str(), "all" | "memory" | "user") {
        Ok(target)
    } else {
        Err(400)
    }
}
fn directory(home: &Path, name: &str) -> Result<Option<PathBuf>, u16> {
    if !home.is_absolute() {
        return Err(403);
    }
    let path = home.join(name);
    match path.symlink_metadata() {
        Ok(meta) if meta.is_dir() => Ok(Some(path)),
        Ok(_) => Err(403),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err(500),
    }
}
type MemoryFile = (&'static str, &'static str, Option<u64>);
fn memory_files(home: &Path, target: &str) -> Result<Vec<MemoryFile>, u16> {
    let dir = directory(home, "memories")?;
    let mut files = Vec::new();
    for (file, key) in MEMORY_FILES {
        if target != "all" && target != key {
            continue;
        }
        let size = match &dir {
            None => None,
            Some(dir) => match dir.join(file).symlink_metadata() {
                Ok(meta) if meta.is_file() => Some(meta.len()),
                Ok(_) => return Err(403),
                Err(e) if e.kind() == io::ErrorKind::NotFound => None,
                Err(_) => return Err(500),
            },
        };
        files.push((file, key, size))
    }
    Ok(files)
}
pub fn memory_sizes(home: &Path) -> Reply {
    let mut sizes = json!({});
    for (_, key, size) in memory_files(home, "all")? {
        sizes[key] = size.unwrap_or_default().into()
    }
    Ok(sizes)
}
/// The caller holds the authorized profile's exclusive mutation lease.
pub fn reset_builtin(home: &Path, target: &str) -> Reply {
    let target = reset_target(target)?;
    let mut deleted = Vec::new();
    for (file, _, size) in memory_files(home, &target)? {
        if size.is_some() {
            fs::remove_file(home.join("memories").join(file)).map_err(|_| 500u16)?;
            deleted.push(file)
        }
    }
    Ok(json!({"ok":true,"deleted":deleted}))
}
fn measure_session(root: PathBuf) -> Result<(u64, u64), u16> {
    let mut pending = vec![root];
    let (mut count, mut bytes) = (0u64, 0u64);
    while let Some(path) = pending.pop() {
        for entry in fs::read_dir(path).map_err(|_| 500u16)?.flatten() {
            let Ok(meta) = entry.metadata() else { continue };
            if meta.is_dir() {
                pending.push(entry.path())
            } else if meta.is_file() {
                count += 1;
                bytes = bytes.checked_add(meta.len()).ok_or(500u16)?
            }
        }
    }
    Ok((count, bytes))
}
pub fn checkpoints(home: &Path) -> Reply {
    let mut rows = BTreeMap::new();
    let mut total = 0u64;
    if let Some(root) = directory(home, "checkpoints")? {
        for entry in fs::read_dir(root).map_err(|_| 500u16)?.flatten() {
            if !entry.file_type().is_ok_and(|t| t.is_dir()) {
                continue;
            }
            let name = entry.file_name().into_string().map_err(|_| 500u16)?;
            let (count, size) = measure_session(entry.path())?;
            total = total.checked_add(size).ok_or(500u16)?;
            rows.insert(
                name.clone(),
                json!({"session":name,"files":count,"bytes":size}),
            );
        }
    }
    Ok(json!({"sessions":rows.into_values().collect::<Vec<_>>(),"total_bytes":total}))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Maintenance {
    Doctor,
    Audit,
    Prune,
}
impl Maintenance {
    pub fn action(self) -> &'static str {
        match self {
            Self::Doctor => "doctor",
            Self::Audit => "security-audit",
            Self::Prune => "checkpoints-prune",
        }
    }
    pub fn arguments(self) -> &'static [&'static str] {
        match self {
            Self::Doctor => &["doctor"],
            Self::Audit => &["security", "audit"],
            Self::Prune => &["checkpoints", "prune"],
        }
    }
}
pub trait OperationHost {
    fn home(&self) -> &Path;
    fn settings(&self) -> &dyn ProfileSettings;
    fn providers(&self) -> Result<BTreeMap<String, ProviderInfo>, u16>;
    /// The host must serialize reset with writers and verify the selected profile.
    fn reset(&self, _target: &str) -> Reply {
        Err(403)
    }
    fn start(&self, _action: Maintenance) -> Reply {
        Err(403)
    }
}
fn status(host: &dyn OperationHost) -> Reply {
    let cfg = host.settings().load()?;
    if !cfg.is_object() {
        return Err(503);
    }
    let active = normalize_provider(cfg["memory"]["provider"].as_str().unwrap_or_default());
    let providers = discover_statuses(active, &host.providers()?);
    let count = pending_count(host.home(), MEMORY).map_err(|_| 500u16)?;
    let files = memory_sizes(host.home())?;
    Ok(json!({"active":active,"providers":providers,"builtin_files":files,"pending_count":count}))
}
fn select(host: &dyn OperationHost, body: &Value) -> Reply {
    let name = normalize_provider(body["provider"].as_str().ok_or(422u16)?);
    edit_settings(host.settings(), |cfg| {
        if !name.is_empty() && !host.providers()?.get(name).is_some_and(ProviderInfo::ready) {
            return Err(400);
        }
        if !cfg["memory"].is_null() && !cfg["memory"].is_object() {
            return Err(409);
        }
        section(cfg, "memory")["provider"] = name.into();
        Ok(json!({"ok":true,"active":name}))
    })
}
pub struct Operations<'a> {
    pub profiles: BTreeMap<String, &'a dyn OperationHost>,
    pub default_profile: &'a str,
    pub writable: bool,
    pub allow_actions: bool,
}
impl Host for Operations<'_> {
    fn authorize(&self, call: &Invocation<'_>) -> bool {
        settings_owner(call, self.default_profile).is_ok()
            && match (call.request.route.method, call.request.route.operation) {
                ("GET", "get_memory_status" | "list_checkpoints") => true,
                ("PUT", "set_memory_provider") => self.writable,
                (
                    "POST",
                    "reset_memory" | "prune_checkpoints" | "run_doctor" | "run_security_audit",
                ) => {
                    self.writable
                        && self.allow_actions
                        && call.principal.is_some_and(|p| p.local_owner)
                }
                _ => false,
            }
    }
    fn invoke(&self, call: Invocation<'_>) -> Reply {
        if !self.authorize(&call) {
            return Err(403);
        }
        let args = call.arguments()?;
        let owner = settings_owner(&call, self.default_profile)?;
        let host = *self.profiles.get(owner).ok_or(404u16)?;
        let op = call.request.route.operation;
        if matches!(op, "reset_memory" | "prune_checkpoints")
            && self.profiles.len() > 1
            && args["profile"].as_str().is_none_or(str::is_empty)
        {
            return Err(400);
        }
        match op {
            "get_memory_status" => status(host),
            "set_memory_provider" => select(host, call.json.ok_or(422u16)?),
            "reset_memory" => {
                let raw = call.json.ok_or(422u16)?["target"]
                    .as_str()
                    .unwrap_or_default();
                host.reset(&reset_target(raw)?)
            }
            "list_checkpoints" => checkpoints(host.home()),
            "prune_checkpoints" => host.start(Maintenance::Prune),
            "run_doctor" => host.start(Maintenance::Doctor),
            "run_security_audit" => host.start(Maintenance::Audit),
            _ => Err(403),
        }
    }
}
