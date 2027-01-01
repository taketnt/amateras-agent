use crate::hermes_cli::web_server::{Kind, Param, Route};
pub const ROUTER: &[Route] = &[
    Route::new("POST", "/api/chat/image-upload", "upload_chat_image")
        .router("files")
        .surface("browser_files")
        .body("ChatImageUpload", true)
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("POST", "/api/chat/media-upload", "upload_chat_media")
        .router("files")
        .surface("browser_files")
        .body("ChatImageUpload", true)
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("GET", "/api/media", "get_media")
        .router("files")
        .params(&[Param::new("path", Kind::Str, true)]),
    Route::new("GET", "/api/media/proxy", "proxy_remote_media")
        .router("files")
        .params(&[Param::new("url", Kind::Str, true)]),
    Route::new("GET", "/api/files", "list_managed_files")
        .router("files")
        .params(&[Param::new("path", Kind::Str, false)]),
    Route::new("GET", "/api/files/read", "read_managed_file")
        .router("files")
        .params(&[Param::new("path", Kind::Str, true)]),
    Route::new("POST", "/api/files/ticket", "issue_file_ticket")
        .router("files")
        .surface("browser_files")
        .body("FileTicketRequest", true),
    Route::new("GET", "/api/files/download", "download_managed_file")
        .router("files")
        .params(&[Param::new("path", Kind::Str, true)]),
    Route::new("GET", "/api/files/stream", "stream_managed_file")
        .router("files")
        .params(&[
            Param::new("path", Kind::Str, true),
            Param::new("profile", Kind::Str, false),
            Param::new("session_id", Kind::Str, false),
        ]),
    Route::new("HEAD", "/api/files/stream", "stream_managed_file")
        .router("files")
        .params(&[
            Param::new("path", Kind::Str, true),
            Param::new("profile", Kind::Str, false),
            Param::new("session_id", Kind::Str, false),
        ]),
    Route::new("POST", "/api/files/upload", "upload_managed_file")
        .router("files")
        .body("ManagedFileUpload", true),
    Route::new(
        "POST",
        "/api/files/upload-stream",
        "upload_managed_file_stream",
    )
    .router("files")
    .body("UploadFile", true)
    .form(&[
        Param::new("path", Kind::Str, true),
        Param::new("overwrite", Kind::Bool, false).fallback("true"),
    ]),
    Route::new("POST", "/api/files/mkdir", "create_managed_directory")
        .router("files")
        .body("ManagedDirectoryCreate", true),
    Route::new("DELETE", "/api/files", "delete_managed_file")
        .router("files")
        .body("ManagedFileDelete", true),
    Route::new("GET", "/api/fs/list", "fs_list")
        .router("files")
        .params(&[
            Param::new("path", Kind::Str, true),
            Param::new("profile", Kind::Str, false),
        ]),
    Route::new("GET", "/api/fs/read-text", "fs_read_text")
        .router("files")
        .params(&[
            Param::new("path", Kind::Str, true),
            Param::new("profile", Kind::Str, false),
            Param::new("session_id", Kind::Str, false),
            Param::new("full", Kind::Bool, false).fallback("false"),
            Param::new("full_html", Kind::Bool, false).fallback("false"),
        ]),
    Route::new("POST", "/api/fs/write-text", "fs_write_text")
        .router("files")
        .body("FsWriteText", true)
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("POST", "/api/fs/rename", "fs_rename")
        .router("files")
        .body("FsRename", true)
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("GET", "/api/fs/read-data-url", "fs_read_data_url")
        .router("files")
        .params(&[
            Param::new("path", Kind::Str, true),
            Param::new("profile", Kind::Str, false),
            Param::new("session_id", Kind::Str, false),
        ]),
    Route::new("GET", "/api/fs/stat", "fs_stat")
        .router("files")
        .params(&[
            Param::new("path", Kind::Str, true),
            Param::new("profile", Kind::Str, false),
            Param::new("session_id", Kind::Str, false),
        ]),
    Route::new("GET", "/api/fs/download", "fs_download")
        .router("files")
        .params(&[
            Param::new("path", Kind::Str, true),
            Param::new("profile", Kind::Str, false),
            Param::new("session_id", Kind::Str, false),
        ]),
    Route::new("HEAD", "/api/fs/download", "fs_download")
        .router("files")
        .params(&[
            Param::new("path", Kind::Str, true),
            Param::new("profile", Kind::Str, false),
            Param::new("session_id", Kind::Str, false),
        ]),
    Route::new("GET", "/api/fs/git-root", "fs_git_root")
        .router("files")
        .params(&[
            Param::new("path", Kind::Str, true),
            Param::new("profile", Kind::Str, false),
        ]),
    Route::new("GET", "/api/fs/default-cwd", "fs_default_cwd")
        .router("files")
        .params(&[Param::new("profile", Kind::Str, false)]),
];

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new("TERMINAL_CWD", InputType::Text, None)]
};

pub fn lookup_media_content_types(key: &str) -> Option<&'static str> {
    match key {
        ".png" => Some("image/png"),
        ".jpg" | ".jpeg" => Some("image/jpeg"),
        ".gif" => Some("image/gif"),
        ".webp" => Some("image/webp"),
        ".svg" => Some("image/svg+xml"),
        ".bmp" => Some("image/bmp"),
        ".ico" => Some("image/x-icon"),
        _ => None,
    }
}

pub const ORDERED_HOME_ONLY_STORES: &[&str] = &["backend_migration", "backend_migration.json"];

pub fn lookup_chat_media_mimes(key: &str) -> Option<&'static str> {
    match key {
        ".wav" => Some("audio/wav"),
        ".mp3" => Some("audio/mpeg"),
        ".m4a" => Some("audio/mp4"),
        ".aac" => Some("audio/aac"),
        ".ogg" | ".oga" | ".opus" => Some("audio/ogg"),
        ".flac" => Some("audio/flac"),
        ".weba" => Some("audio/webm"),
        ".mp4" | ".m4v" => Some("video/mp4"),
        ".mov" => Some("video/quicktime"),
        ".webm" => Some("video/webm"),
        ".mkv" => Some("video/x-matroska"),
        ".avi" => Some("video/x-msvideo"),
        ".mpeg" | ".mpg" => Some("video/mpeg"),
        _ => None,
    }
}

pub fn matches_streamable_media_extensions(value: &str) -> bool {
    matches!(
        value,
        ".avi"
            | ".flac"
            | ".m4a"
            | ".mkv"
            | ".mov"
            | ".mp3"
            | ".mp4"
            | ".ogg"
            | ".opus"
            | ".wav"
            | ".webm"
    )
}

pub const ORDERED_MEDIA_PROXY_ALLOWED_HOSTS: &[&str] = &[
    "fal.media",
    "fal.run",
    "v3.fal.media",
    "storage.googleapis.com",
    "*.fal.media",
    "*.fal.run",
];

pub fn lookup_fs_mime_types(key: &str) -> Option<&'static str> {
    match key {
        ".avi" => Some("video/x-msvideo"),
        ".bmp" => Some("image/bmp"),
        ".flac" => Some("audio/flac"),
        ".gif" => Some("image/gif"),
        ".jpeg" | ".jpg" => Some("image/jpeg"),
        ".m4a" => Some("audio/mp4"),
        ".mkv" => Some("video/x-matroska"),
        ".mov" => Some("video/quicktime"),
        ".mp3" => Some("audio/mpeg"),
        ".mp4" => Some("video/mp4"),
        ".ogg" => Some("audio/ogg"),
        ".opus" => Some("audio/ogg; codecs=opus"),
        ".png" => Some("image/png"),
        ".svg" => Some("image/svg+xml"),
        ".wav" => Some("audio/wav"),
        ".webm" => Some("video/webm"),
        ".webp" => Some("image/webp"),
        _ => None,
    }
}

pub const MEDIA_MAX_BYTES: usize = 25 * 1024 * 1024;
pub const LINK_CHAIN_MAX_HOPS: usize = 40;
pub const FS_TEXT_SOURCE_MAX_BYTES: usize = 64 * 1024 * 1024;
pub const FS_TEXT_PREVIEW_MAX_BYTES: usize = 8 * 1024 * 1024;
pub const FS_TEXT_WRITE_MAX_BYTES: usize = 8 * 1024 * 1024;
pub const MEDIA_PROXY_TIMEOUT_S: f64 = 20.0;
pub const MEDIA_PROXY_MAX_REDIRECTS: usize = 3;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Terminal {
        backend || "local",
        cwd,
    }
}

crate::native::inputs::required! {
    Item {
        name,
    }
    Listing {
        entries,
    }
    Stored {
        path,
    }
    Validators {
        etag ["ETag"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    CfgTerminal {
        cwd,
    }
}

crate::native::inputs::assign! {
    Listing {
        set_entries ["entries"],
    }
    RunKwargs {
        set_creationflags ["creationflags"],
    }
    Terminal {
        set_cwd ["cwd"],
    }
}

crate::native::inputs::normalized! {
    Terminal {
        backend_strip_lower ["backend"] trim_lower true true => "local",
    }
}

use crate::{
    agent::file_safety,
    hermes_cli::{
        home_data_layout as layout,
        web_deps::{Host, Invocation},
        web_routers::chat_workspaces::{permits, workspace_path},
    },
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Component, Path, PathBuf},
};

fn sensitive_name(name: &str) -> bool {
    file_safety::is_credential_name(name)
        || layout::HOME_ENV_FILES.contains(&name)
        || layout::SECRET_CACHE_FILES.contains(&name)
        || name == layout::PROXY_TOKEN_FILE
        || ORDERED_HOME_ONLY_STORES.contains(&name)
        || file_safety::ORDERED_SHELL_RC_FILES.contains(&name)
        || matches!(
            name,
            "auth.json"
                | "auth.lock"
                | "credentials"
                | "config.yaml"
                | ".anthropic_oauth.json"
                | "google_token.json"
                | "google_client_secret.json"
                | "google_oauth_pending.json"
                | "google_oauth.json"
                | "webhook_subscriptions.json"
                | "vault.key"
                | "vault.json.enc"
                | "state.db"
                | "state.db-wal"
                | "state.db-shm"
        )
}
fn hidden(name: &str) -> bool {
    matches!(
        name,
        ".git"
            | ".hg"
            | ".svn"
            | ".cache"
            | ".next"
            | ".turbo"
            | ".venv"
            | "__pycache__"
            | "build"
            | "dist"
            | "node_modules"
            | "target"
            | "venv"
    )
}
pub(super) fn blocked(path: &Path) -> bool {
    if file_safety::pseudo_filesystem(path) {
        return true;
    }
    let mut names = String::from("/");
    for part in path.components() {
        match part {
            Component::RootDir | Component::Prefix(_) | Component::CurDir => continue,
            Component::ParentDir => return true,
            Component::Normal(name) => {
                let Some(name) = name.to_str() else {
                    return true;
                };
                let lower = name.to_lowercase();
                if name.chars().any(char::is_control)
                    || name.contains(['\\', ':'])
                    || sensitive_name(&lower)
                    || hidden(&lower)
                {
                    return true;
                }
                names.push_str(&lower);
                names.push('/');
            }
        }
    }
    layout::CREDENTIAL_STORE_DIRS
        .iter()
        .chain(file_safety::ORDERED_HOME_CREDENTIAL_DIRS)
        .any(|dir| names.contains(&format!("/{dir}/")))
}
#[cfg(unix)]
fn file_identity(metadata: &fs::Metadata) -> (u64, u64, i128, i128) {
    use std::os::unix::fs::MetadataExt;
    let ns = |s: i64, n: i64| i128::from(s) * 1_000_000_000 + i128::from(n);
    (
        metadata.dev(),
        metadata.ino(),
        ns(metadata.mtime(), metadata.mtime_nsec()),
        ns(metadata.ctime(), metadata.ctime_nsec()),
    )
}
#[cfg(not(unix))]
fn file_identity(metadata: &fs::Metadata) -> (u64, u64, i128, i128) {
    let ns = |time: std::io::Result<std::time::SystemTime>| {
        time.ok()
            .and_then(|v| v.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_nanos() as i128)
    };
    (0, 0, ns(metadata.modified()), ns(metadata.created()))
}
fn stat(path: &str, meta: &fs::Metadata) -> Value {
    let (dev, ino, mtime, ctime) = file_identity(meta);
    let size = meta.len();
    let key = format!("{path}\0{dev}\0{ino}\0{size}\0{mtime}\0{ctime}");
    let stamp = format!("{:x}", Sha256::digest(key));
    json!({"path":path,"size":size,"mtimeMs":mtime as f64/1_000_000.,"stamp":&stamp[..32]})
}

/// Only the embedding host can add directories. Capture one level at a
/// time, on the host's worker thread, before handing the snapshot to App.
/// HTTP parameters are lookup keys and never initiate filesystem I/O.
pub struct WorkspaceFiles {
    profile: String,
    home: PathBuf,
    cwd: PathBuf,
    branch: Option<String>,
    sessions: BTreeSet<String>,
    directories: BTreeMap<PathBuf, Directory>,
}
struct Directory {
    git: bool,
    entries: Vec<Value>,
    files: BTreeMap<PathBuf, Value>,
}
fn trusted_dir(dir: &Path) -> Result<PathBuf, u16> {
    if !dir.is_absolute() || dir.parent().is_none() || blocked(dir) {
        return Err(403);
    }
    let resolved = dir.canonicalize().map_err(|_| 404u16)?;
    if resolved != dir || !resolved.is_dir() || blocked(&resolved) {
        return Err(403);
    }
    Ok(resolved)
}
impl Directory {
    fn capture(dir: &Path) -> Result<Self, u16> {
        let mut entries = vec![];
        let mut files = BTreeMap::new();
        let mut git = false;
        for (index, row) in fs::read_dir(dir).map_err(|_| 403u16)?.enumerate() {
            if index >= 50_000 {
                return Err(413);
            }
            let row = row.map_err(|_| 503u16)?;
            let Ok(name) = row.file_name().into_string() else {
                continue;
            };
            let Ok(kind) = row.file_type() else { continue };
            if !kind.is_dir() && !kind.is_file() {
                continue;
            }
            if name == ".git" {
                git = true;
                continue;
            }
            let path = row.path();
            if blocked(&path) {
                continue;
            }
            let Some(raw) = path.to_str() else { continue };
            if kind.is_file() {
                let Ok(meta) = row.metadata() else { continue };
                if !meta.is_file() {
                    continue;
                }
                files.insert(path.clone(), stat(raw, &meta));
            }
            entries.push(json!({"name":name,"path":raw,"isDirectory":kind.is_dir()}))
        }
        entries.sort_by_cached_key(|v| {
            let name = v["name"].as_str().unwrap_or_default();
            (
                v["isDirectory"] != true,
                name.to_lowercase(),
                name.to_owned(),
            )
        });
        Ok(Self {
            git,
            entries,
            files,
        })
    }
}
impl WorkspaceFiles {
    /// Supply canonical, already authorized local paths and optional branch
    /// information from the host. No Git config, hooks or programs run here.
    pub fn new(profile: &str, home: &Path, cwd: &Path, branch: Option<&str>) -> Result<Self, u16> {
        if profile.trim() != profile
            || profile.is_empty()
            || profile == "all"
            || profile.chars().any(char::is_control)
            || branch
                .is_some_and(|s| s.is_empty() || s.len() > 1024 || s.chars().any(char::is_control))
        {
            return Err(400);
        }
        let home = trusted_dir(home)?;
        let cwd = trusted_dir(cwd)?;
        let mut snapshot = Self {
            profile: profile.into(),
            home,
            cwd: cwd.clone(),
            branch: branch.map(str::to_owned),
            sessions: BTreeSet::new(),
            directories: BTreeMap::new(),
        };
        snapshot.capture(&cwd)?;
        Ok(snapshot)
    }
    /// Register a session only when authorized for this entire snapshot.
    pub fn allow_session(&mut self, id: &str) -> Result<(), u16> {
        if id.is_empty() || id.len() > 512 || id.trim() != id || id.chars().any(char::is_control) {
            return Err(400);
        }
        self.sessions.insert(id.to_string());
        Ok(())
    }
    pub fn capture(&mut self, dir: &Path) -> Result<(), u16> {
        let dir = trusted_dir(dir)?;
        let data = Directory::capture(&dir)?;
        self.directories.insert(dir, data);
        Ok(())
    }
    fn file(&self, path: &Path) -> Option<&Value> {
        self.directories.get(path.parent()?)?.files.get(path)
    }
    fn listing(&self, path: &Path) -> Result<Value, u16> {
        if let Some(dir) = self.directories.get(path) {
            return Ok(json!({"entries":dir.entries}));
        }
        if self.file(path).is_some() {
            return Ok(json!({"entries":[],"error":"ENOTDIR"}));
        }
        let parent = path
            .parent()
            .and_then(|p| self.directories.get(p))
            .ok_or(403u16)?;
        if parent
            .entries
            .iter()
            .any(|r| r["path"].as_str() == path.to_str())
        {
            return Err(403);
        }
        Ok(json!({"entries":[],"error":"ENOENT"}))
    }
    fn git_root(&self, path: &Path) -> Result<Value, u16> {
        let start = if self.file(path).is_some() {
            path.parent().ok_or(403u16)?
        } else {
            path
        };
        if !self.directories.contains_key(start) {
            return Err(403);
        }
        for parent in start.ancestors().take(50) {
            let Some(dir) = self.directories.get(parent) else {
                break;
            };
            if dir.git {
                return Ok(json!({"root":parent}));
            }
        }
        Ok(json!({"root":null}))
    }
}
impl Host for WorkspaceFiles {
    fn authorize(&self, call: &Invocation<'_>) -> bool {
        permits(call, &self.profile)
            && matches!(
                call.request.route.operation,
                "fs_list" | "fs_stat" | "fs_git_root" | "fs_default_cwd"
            )
            && call
                .request
                .query
                .get("session_id")
                .is_none_or(|id| self.sessions.contains(id))
    }
    fn invoke(&self, call: Invocation<'_>) -> Result<Value, u16> {
        if !self.authorize(&call) {
            return Err(403);
        }
        let args = call.arguments()?;
        let operation = call.request.route.operation;
        if operation == "fs_default_cwd" {
            return Ok(json!({"cwd":self.cwd,"branch":self.branch}));
        }
        let path = workspace_path(args["path"].as_str().ok_or(422u16)?, &self.home)?;
        if blocked(&path) {
            return Err(403);
        }
        match operation {
            "fs_list" => self.listing(&path),
            "fs_stat" => self.file(&path).cloned().ok_or(404),
            "fs_git_root" => self.git_root(&path),
            _ => Err(403),
        }
    }
}
