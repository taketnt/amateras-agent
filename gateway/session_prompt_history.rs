//! Prompt-toolkit compatible history under an authenticated profile home.
use super::session_contract::{AuthorityRefusal, SessionActor, SessionResult};
use serde_json::{json, Value};
use std::{
    collections::HashSet,
    fs::{self, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::Mutex,
};
static LOCK: Mutex<()> = Mutex::new(());
const MAX_ENTRIES: usize = 1000;
const MAX_ENTRY_CHARS: usize = 2000;
pub struct History<'a> {
    pub actor: &'a SessionActor,
    pub profile: &'a str,
    pub home: &'a Path,
    pub same_owner: &'a dyn Fn(&str) -> bool,
    pub profile_matches: &'a dyn Fn(&str, &Path) -> bool,
    pub carries_credential: &'a dyn Fn(&str) -> bool,
}
fn io<E>(_: E) -> AuthorityRefusal {
    AuthorityRefusal::new("storage_unavailable")
}
fn invalid() -> AuthorityRefusal {
    AuthorityRefusal::new("invalid_params")
}
fn entries(raw: &str) -> Vec<String> {
    let mut result = Vec::new();
    let mut lines = Vec::new();
    for line in raw.lines() {
        if let Some(v) = line.strip_prefix('+') {
            lines.push(v)
        } else if !lines.is_empty() {
            result.push(lines.join("\n"));
            lines.clear()
        }
    }
    if !lines.is_empty() {
        result.push(lines.join("\n"))
    }
    result.reverse();
    result
}
impl History<'_> {
    fn path(&self, params: &Value, add: bool) -> SessionResult<PathBuf> {
        if params
            .as_object()
            .ok_or_else(invalid)?
            .keys()
            .any(|k| !(k == "profile" || add && k == "text"))
        {
            return Err(invalid());
        }
        if self.actor.profile_id != self.profile
            || !self.actor.capabilities.contains("session:submit")
            || !(self.same_owner)(&self.actor.subject)
        {
            return Err(AuthorityRefusal::new("permission_denied"));
        }
        if let Some(p) = params.get("profile") {
            let name = p.as_str().ok_or_else(invalid)?;
            if !name.is_empty() && !(self.profile_matches)(name, self.home) {
                return Err(AuthorityRefusal::new("profile_mismatch"));
            }
        }
        let path = self.home.join(".amateras_history");
        match path.symlink_metadata() {
            Ok(m) if !m.is_file() => return Err(io(())),
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(io(e)),
            _ => {}
        }
        Ok(path)
    }
    pub fn list_history(&self, params: &Value) -> SessionResult<Value> {
        let _lock = LOCK.lock().map_err(io)?;
        let path = self.path(params, false)?;
        let raw = match fs::read_to_string(path) {
            Ok(s) => s,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(e) => return Err(io(e)),
        };
        let mut seen = HashSet::new();
        let items: Vec<_> = entries(&raw)
            .into_iter()
            .map(|s| s.trim().to_owned())
            .filter(|s| {
                !s.is_empty()
                    && s.chars().count() <= MAX_ENTRY_CHARS
                    && !(self.carries_credential)(s)
                    && seen.insert(s.clone())
            })
            .take(MAX_ENTRIES)
            .collect();
        Ok(json!({"entries":items}))
    }
    pub fn add_history(&self, params: &Value) -> SessionResult<Value> {
        let text = params["text"].as_str().ok_or_else(invalid)?.trim();
        let _lock = LOCK.lock().map_err(io)?;
        let path = self.path(params, true)?;
        if text.is_empty() || (self.carries_credential)(text) {
            return Ok(json!({"ok":true,"remembered":false}));
        }
        let mut options = OpenOptions::new();
        options.read(true).create(true).append(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(path).map_err(io)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::{MetadataExt, PermissionsExt};
            if file.metadata().map_err(io)?.nlink() != 1 {
                return Err(io(()));
            }
            file.set_permissions(fs::Permissions::from_mode(0o600))
                .map_err(io)?;
        }
        let mut raw = String::new();
        file.read_to_string(&mut raw).map_err(io)?;
        if entries(&raw).first().map(String::as_str) != Some(text) {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_err(io)?
                .as_secs();
            let mut block = format!("\n# {now}\n");
            for line in text.split('\n') {
                block.push('+');
                block.push_str(line);
                block.push('\n')
            }
            file.write_all(block.as_bytes()).map_err(io)?;
        }
        Ok(json!({"ok":true,"remembered":true}))
    }
}

crate::native::inputs::fields! {
    Params {
        profile,
        text,
    }
}

crate::native::inputs::required! {
    Params {
        profile,
    }
}

crate::native::inputs::checks! {
    Params {
        has_profile ["profile"] truthy,
    }
}
