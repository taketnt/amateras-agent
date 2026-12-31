//! Classify a requested path locally. Never read credentials or mount them.
use std::path::{Component, Path, PathBuf};
pub fn is_agent_state(relative: &Path) -> bool {
    let mut parts = Vec::new();
    for p in relative.components() {
        let Component::Normal(s) = p else { return true };
        let Some(s) = s.to_str() else { return true };
        if s.contains(['\\', ':']) {
            return true;
        }
        parts.push(s.to_ascii_lowercase());
    }
    let root = if parts.first().is_some_and(|v| v == "profiles") {
        parts.get(2)
    } else {
        parts.first()
    };
    root.is_none_or(|p| {
        p.starts_with("state.db-")
            || matches!(
                p.as_str(),
                "state.db"
                    | ".env"
                    | "sessions"
                    | "config.yaml"
                    | "auth.json"
                    | "cron"
                    | "gateway"
                    | "memories"
                    | "mcp-tokens"
                    | "logs"
                    | "profiles"
                    | "skills"
            )
    })
}
pub fn contained_host_path(home: &Path, relative: &Path) -> Option<PathBuf> {
    if !home.is_absolute() || is_agent_state(relative) {
        return None;
    }
    let base = home.canonicalize().ok()?;
    let mut cursor = base.clone();
    for part in relative.components() {
        cursor.push(part);
        if cursor.symlink_metadata().ok()?.file_type().is_symlink() {
            return None;
        }
    }
    let file = cursor.canonicalize().ok()?;
    (file.starts_with(base) && file.is_file()).then_some(file)
}

crate::hermes_cli::config::readers! {
    LoadUserConfigEffective {
        terminal_credential_files ["terminal", "credential_files"],
    }
}

pub fn matches_home_relative_backends(value: &str) -> bool {
    matches!(value, "ssh" | "daytona" | "vercel_sandbox")
}

pub fn matches_mountable_service_tokens(value: &str) -> bool {
    matches!(value, "google_token.json" | "google_client_secret.json")
}
