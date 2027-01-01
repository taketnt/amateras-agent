use crate::hermes_cli::web_server::{Kind, Param, Route};
pub const ROUTER: &[Route] = &[
    Route::new("GET", "/api/chat/workspaces", "get_chat_workspaces")
        .router("chat_workspaces")
        .params(&[
            Param::new("profile", Kind::Str, false),
            Param::new("scan", Kind::Bool, false).fallback("false"),
        ]),
];

crate::native::inputs::required! {
    Policy {
        enabled,
    }
}

use crate::{
    agent::file_safety,
    hermes_cli::{
        dashboard_auth::base::Source,
        projects_db,
        web_deps::{Host, Invocation},
        web_server_sessions::{History, Response, Storage},
    },
    tui_gateway::methods_projects::DiscoveryPolicy,
};
use rusqlite::Connection;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// Resolve the directory for a new local chat. The caller must still
/// authorize the resolved directory for the session before launching it.
pub fn resolve_chat_cwd(raw: Option<&str>, home: &Path) -> Result<Option<PathBuf>, u16> {
    let Some(raw) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    let path = workspace_path(raw, home)?;
    let dir = path.canonicalize().map_err(|_| 400u16)?;
    if !dir.is_dir() || file_safety::pseudo_filesystem(&dir) {
        return Err(400);
    }
    Ok(Some(dir))
}
pub(super) fn workspace_path(raw: &str, home: &Path) -> Result<PathBuf, u16> {
    if raw.is_empty()
        || raw.len() > 4096
        || raw.chars().any(char::is_control)
        || file_safety::is_nt_namespace_path(raw)
        || raw.starts_with("//")
        || raw.starts_with(r"\\")
    {
        return Err(400);
    }
    let value = if raw == "~" {
        home.to_owned()
    } else if let Some(s) = raw.strip_prefix("~/") {
        home.join(s.trim_start_matches('/'))
    } else {
        PathBuf::from(raw)
    };
    if !value.is_absolute() || file_safety::pseudo_filesystem(&value) {
        return Err(400);
    }
    Ok(value)
}
pub(super) fn permits(call: &Invocation<'_>, profile: &str) -> bool {
    call.request.route.method == "GET"
        && !profile.is_empty()
        && profile != "all"
        && call
            .request
            .query
            .get("profile")
            .is_none_or(|p| p == profile)
        && call.principal.is_some_and(|p| {
            p.valid()
                && matches!(p.source, Source::Session | Source::Native | Source::Bearer)
                && p.profile.as_deref().is_none_or(|own| own == profile)
        })
}

/// Bind one host-selected profile and its read-only stores. Passing None
/// for a not-yet-created session database never initializes it.
pub struct ChatWorkspaces<'a> {
    pub profile: &'a str,
    pub projects: &'a Connection,
    pub sessions: Option<&'a Connection>,
    pub policy: &'a DiscoveryPolicy,
    pub default_cwd: &'a Path,
}
impl ChatWorkspaces<'_> {
    fn session_rows(&self) -> Result<Vec<Value>, u16> {
        let Some(db) = self.sessions else {
            return Ok(vec![]);
        };
        let tx = db.unchecked_transaction().available()?;
        let history = History {
            db: &tx,
            profile: self.profile,
            now: 0.,
        };
        let rows = history.collection_rows(&json!({"order":"recent","archived":"exclude"}))?;
        tx.commit().available()?;
        Ok(rows)
    }
    fn list(&self, scan: bool) -> Response {
        if projects_db::profile(self.projects).available()? != self.profile {
            return Err(403);
        }
        let home = self.policy.home_dir();
        let default = self.default_cwd.to_str().ok_or(503u16)?;
        if !self.default_cwd.is_absolute() || file_safety::pseudo_filesystem(self.default_cwd) {
            return Err(503);
        }
        let rows = self.session_rows()?;
        let projects = projects_db::list_projects(self.projects, false).available()?;
        let repos = self
            .policy
            .chat_repos(self.projects, &rows, scan)
            .map_err(|_| 503u16)?;
        Ok(
            json!({"projects":projects,"repos":repos,"default_cwd":default,"home":home.to_str().ok_or(503u16)?,
            "scan_enabled":self.policy.scan_enabled()}),
        )
    }
}
impl Host for ChatWorkspaces<'_> {
    fn authorize(&self, call: &Invocation<'_>) -> bool {
        call.request.route.operation == "get_chat_workspaces" && permits(call, self.profile)
    }
    fn invoke(&self, call: Invocation<'_>) -> Response {
        if !self.authorize(&call) {
            return Err(403);
        }
        self.list(call.arguments()?["scan"] == true)
    }
}
