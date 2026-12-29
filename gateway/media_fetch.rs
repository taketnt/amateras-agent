//! Two-stage sandbox media validation. This module has no network or shell access.
use super::media_policy::MediaPolicy;
use std::path::{Path, PathBuf};
pub const FETCH_MAX_BYTES: u64 = 50 * 1024 * 1024;
const SYSTEM: &[&str] = &[
    "/etc", "/proc", "/sys", "/dev", "/root", "/boot", "/var/log", "/var/lib", "/var/run",
];
const PERSONAL: &[&str] = &[
    ".ssh",
    ".aws",
    ".gnupg",
    ".kube",
    ".docker",
    ".config",
    ".azure",
    ".gcloud",
    ".claude",
    ".claude.json",
    ".codex",
    "library/keychains",
    ".netrc",
    "_netrc",
    ".pgpass",
    ".npmrc",
    ".pypirc",
    ".git-credentials",
];
const PROTECTED: &[&str] = &[
    ".env",
    ".op.env",
    "auth.json",
    "auth.lock",
    "credentials",
    "config.yaml",
    ".anthropic_oauth.json",
    "google_token.json",
    "google_client_secret.json",
    "google_oauth_pending.json",
    "auth/google_oauth.json",
    "webhook_subscriptions.json",
    "bws_cache.json",
    "bws_cache.enc.json",
    "op_cache.json",
    "photon-sidecar.json",
    "cache/bws_cache.json",
    "cache/bws_cache.enc.json",
    "cache/op_cache.json",
    "runtime/photon-sidecar.json",
    "proxy_token",
    "mcp-tokens",
    "vault",
    "pairing",
    "platforms/pairing",
    "whatsapp/session",
    "platforms/whatsapp/session",
    "matrix/store",
    "platforms/matrix/store",
    "backend_migration",
    "webapp",
    "sessions",
    "browser-profile",
    "state.db",
    "state.db-wal",
    "state.db-shm",
    "state.db-journal",
    "kanban.db",
    "kanban.db-wal",
    "kanban.db-shm",
    "kanban.db-journal",
];

fn normalize(path: &str) -> Option<String> {
    if !path.starts_with('/') || path.contains('\\') || path.chars().any(char::is_control) {
        return None;
    }
    let mut parts = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            s => parts.push(s),
        }
    }
    Some(format!("/{}", parts.join("/")))
}
fn under(path: &str, root: &str) -> bool {
    path == root || path.strip_prefix(root).is_some_and(|s| s.starts_with('/'))
}
fn denied_home(rel: &str) -> bool {
    if PERSONAL.iter().any(|p| under(rel, p)) {
        return true;
    }
    let Some(mut sub) = rel.strip_prefix(".amateras/") else {
        return false;
    };
    while let Some(profiles) = sub.strip_prefix("profiles/") {
        let Some((_, rest)) = profiles.split_once('/') else {
            return true;
        };
        sub = rest
    }
    PROTECTED.iter().any(|p| under(sub, p))
}
pub fn remote_path_is_denied(path: &str, remote_home: Option<&str>) -> bool {
    let Some(target) = normalize(path) else {
        return true;
    };
    let home = remote_home.and_then(normalize);
    if remote_home.is_some() && home.is_none() {
        return true;
    }
    let folded = target.to_lowercase().replace('ſ', "s");
    if SYSTEM
        .iter()
        .any(|&p| under(&folded, p) && !(p == "/root" && home.as_deref() == Some(p)))
    {
        return true;
    }
    if folded == "/" {
        return true;
    }
    // Also check other users' credential directories, even when the active home is known.
    if folded
        .match_indices('/')
        .any(|(i, _)| denied_home(&folded[i + 1..]))
    {
        return true;
    }
    let name = folded.rsplit('/').next().unwrap_or_default();
    matches!(name, ".env" | ".envrc" | ".op.env") || name.starts_with(".env.")
}
pub struct RemoteCandidate {
    path: String,
    home: Option<String>,
}
impl RemoteCandidate {
    pub fn path(&self) -> &str {
        &self.path
    }
}
pub fn prepare_remote_media(
    path: &str,
    remote_home: Option<&str>,
    policy: &MediaPolicy,
    active_remote: bool,
) -> Option<RemoteCandidate> {
    if policy.media_delivery_strict() || !active_remote {
        return None;
    }
    let raw = path
        .trim()
        .trim_start_matches(['\x60', '"', '\''])
        .trim_end_matches(['\x60', '"', '\'', ',', '.', ';', ':', ')', '}', ']'])
        .trim();
    let candidate = if let Some(tail) = raw.strip_prefix("~/") {
        normalize(&format!("{}/{tail}", remote_home?))?
    } else {
        normalize(raw)?
    };
    if remote_path_is_denied(&candidate, remote_home) {
        return None;
    }
    Some(RemoteCandidate {
        path: candidate,
        home: remote_home.map(str::to_owned),
    })
}
pub struct FetchPlan {
    pub source: String,
    pub destination: PathBuf,
    pub max_bytes: u64,
}
/// The host supplies the real path for this exact candidate and must read the same open file.
pub fn fetch_remote_media(
    candidate: RemoteCandidate,
    resolved: &str,
    cache: &Path,
    nonce: &str,
) -> Option<FetchPlan> {
    let source = normalize(resolved)?;
    if source != resolved
        || remote_path_is_denied(&source, candidate.home.as_deref())
        || !cache.is_absolute()
    {
        return None;
    }
    if nonce.len() != 12 || !nonce.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let name: String = source
        .rsplit('/')
        .next()?
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, '_' | '.' | '-') {
                c
            } else {
                '_'
            }
        })
        .collect();
    if name.is_empty() || name.len() > 220 {
        return None;
    }
    Some(FetchPlan {
        source,
        destination: cache.join(format!("remote_{nonce}_{name}")),
        max_bytes: FETCH_MAX_BYTES,
    })
}
impl FetchPlan {
    /// Accept only a host-validated, newly created regular file in the configured cache.
    pub fn validate_cached(
        &self,
        bytes: u64,
        regular_new_file: bool,
        validate: impl FnOnce(&Path) -> bool,
    ) -> Option<&Path> {
        (regular_new_file && bytes <= FETCH_MAX_BYTES && validate(&self.destination))
            .then_some(self.destination.as_path())
    }
}
