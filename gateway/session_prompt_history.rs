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
fn history_lock(home: &Path) -> SessionResult<std::sync::Arc<Mutex<()>>> {
    use std::{
        collections::HashMap,
        sync::{Arc, LazyLock, Weak},
    };
    static LOCKS: LazyLock<Mutex<HashMap<PathBuf, Weak<Mutex<()>>>>> =
        LazyLock::new(Default::default);
    let mut locks = LOCKS.lock().map_err(io)?;
    locks.retain(|_, v| v.strong_count() > 0);
    let key = home.canonicalize().map_err(io)?;
    let slot = locks.entry(key).or_default();
    let lock = slot.upgrade().unwrap_or_default();
    *slot = Arc::downgrade(&lock);
    Ok(lock)
}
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
use super::{
    owner_identity::same_owner,
    session_controls::{denied, AuthorityConnection, ControlResult},
};
use crate::agent::redact::carries_credential;
use std::{
    fs::File,
    io::{Seek, SeekFrom},
};

const LIST: &str = "prompt.history.list";
const ADD: &str = "prompt.history.add";
const HISTORY_FILE: &str = ".amateras_history";
const MAX_SCAN: u64 = 16 * 1024 * 1024;
const BLOCK: usize = 64 * 1024;

pub fn history_method(m: &str) -> bool {
    matches!(m, LIST | ADD)
}

pub(crate) fn authorize(a: &AuthorityConnection, m: &str, p: &Value) -> ControlResult<()> {
    if !history_method(m) {
        return Err(invalid());
    }
    a.authorize("session:read", p)?;
    a.authorize("session:submit", p)?;
    crate::tui_gateway::contracts::registry::v1(m)
        .ok_or_else(invalid)?
        .check_input(p)
        .map_err(|_| invalid())
}

/// The owner supplies the authenticated installation, never a path from the
/// request. Pin the directory and its ownership until the call returns.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistoryScope {
    pub profile: String,
    pub owner: String,
    pub home: PathBuf,
    pub generation: u64,
    pub writable: bool,
}
pub trait HistoryHost {
    fn history_scope(&self, a: &AuthorityConnection) -> ControlResult<HistoryScope>;
    /// Optional extra exclusions. The built-in checks cannot be disabled.
    fn exclude_prompt(&self, _: &str) -> bool {
        false
    }
}

pub fn dispatch(
    host: &impl HistoryHost,
    a: &AuthorityConnection,
    m: &str,
    p: &Value,
) -> ControlResult {
    authorize(a, m, p)?;
    let initial = host.history_scope(a)?;
    if initial.profile != a.profile()
        || !crate::hermes_cli::profiles::valid_id(&initial.profile)
        || initial.owner.trim().is_empty()
        || !same_owner(&initial.owner, a.subject(), None)
        || !initial.home.is_absolute()
        || fs::canonicalize(&initial.home).ok().as_ref() != Some(&initial.home)
        || (m == ADD && !initial.writable)
    {
        return Err(denied());
    }
    let current = || {
        if host.history_scope(a)? != initial {
            return Err(denied());
        }
        Ok(())
    };
    let lock = history_lock(&initial.home)?;
    let _guard = lock.lock().map_err(io)?;
    current()?;
    let path = history_path(&initial.home)?;
    let exclude = |text: &str| host.exclude_prompt(text);
    if m == LIST {
        let reply = list(&path, &exclude)?;
        current()?;
        Ok(reply)
    } else {
        append(
            &path,
            p["text"].as_str().ok_or_else(invalid)?,
            &exclude,
            current,
        )
    }
}

fn regular(meta: &fs::Metadata) -> SessionResult<()> {
    if !meta.is_file() {
        return Err(io(()));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.nlink() != 1 {
            return Err(io(()));
        }
    }
    Ok(())
}

fn history_path(home: &Path) -> SessionResult<PathBuf> {
    if !home.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        return Err(io(()));
    }
    let path = home.join(HISTORY_FILE);
    match path.symlink_metadata() {
        Ok(meta) => regular(&meta)?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(io(e)),
    }
    Ok(path)
}

fn verify(file: &File, path: &Path) -> SessionResult<()> {
    let held = file.metadata().map_err(io)?;
    let named = path.symlink_metadata().map_err(io)?;
    regular(&held)?;
    regular(&named)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if held.dev() != named.dev() || held.ino() != named.ino() {
            return Err(io(()));
        }
    }
    Ok(())
}

fn open(path: &Path, write: bool) -> SessionResult<Option<File>> {
    let mut opts = OpenOptions::new();
    opts.read(true).create(write).append(write);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
        // O_NOFOLLOW and O_NONBLOCK also protect against a late FIFO swap.
        #[cfg(any(target_os = "linux", target_os = "android"))]
        opts.custom_flags(0x20000 | 0x800);
        #[cfg(any(target_os = "macos", target_os = "freebsd"))]
        opts.custom_flags(0x100 | 0x4);
    }
    let file = match opts.open(path) {
        Ok(f) => f,
        Err(e) if !write && e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(io(e)),
    };
    verify(&file, path)?;
    Ok(Some(file))
}

/// Visit whole prompt-toolkit records, newest first. Stop on a full page.
/// A truncated tail window is never interpreted as a new first prompt.
fn visit(
    file: &mut File,
    max_bytes: usize,
    mut accept: impl FnMut(Option<&str>) -> bool,
) -> SessionResult<()> {
    let mut end = file.metadata().map_err(io)?.len();
    let floor = end.saturating_sub(MAX_SCAN);
    let mut block = vec![0u8; BLOCK];
    let mut line = Vec::new();
    let mut oversized = false;
    let mut record = Vec::new();
    let mut in_record = false;
    let mut bad = false;
    let mut consume = |line: &mut Vec<u8>, oversized: bool| {
        // Both the input bytes and the order of the lines are reversed.
        if line.last() == Some(&b'+') {
            line.pop();
            if in_record && !bad {
                record.push(b'\n');
            }
            in_record = true;
            if oversized || record.len() + line.len() > max_bytes {
                bad = true;
            }
            if !bad {
                if line.first() == Some(&b'\r') {
                    record.extend_from_slice(&line[1..]);
                } else {
                    record.extend_from_slice(line);
                }
            }
        } else if in_record {
            record.reverse();
            let entry = if bad {
                None
            } else {
                std::str::from_utf8(&record).ok()
            };
            if accept(entry) {
                return true;
            }
            record.clear();
            in_record = false;
            bad = false;
        }
        line.clear();
        false
    };
    while end > floor {
        let n = (end - floor).min(BLOCK as u64) as usize;
        end -= n as u64;
        file.seek(SeekFrom::Start(end)).map_err(io)?;
        file.read_exact(&mut block[..n]).map_err(io)?;
        for &b in block[..n].iter().rev() {
            if b == b'\n' {
                if consume(&mut line, oversized) {
                    return Ok(());
                }
                oversized = false;
            } else if line.len() < max_bytes + 2 {
                line.push(b);
            } else {
                // Keep the first byte of a long line so it cannot split a
                // multi-line record into individually visible fragments.
                oversized = true;
                *line.last_mut().expect("nonempty line") = b;
            }
        }
    }
    if floor == 0 && !consume(&mut line, oversized) {
        consume(&mut line, false);
    }
    Ok(())
}

fn forbidden(text: &str, extra: &dyn Fn(&str) -> bool) -> bool {
    text.is_empty()
        || text
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\t'))
        || carries_credential(text)
        || extra(text)
}
fn list(path: &Path, extra: &dyn Fn(&str) -> bool) -> SessionResult<Value> {
    let mut items = vec![];
    let Some(mut file) = open(path, false)? else {
        return Ok(json!({"entries":[]}));
    };
    let mut seen = HashSet::new();
    let mut budget = crate::tui_gateway::transport::MAX_FRAME - 4096;
    visit(&mut file, MAX_ENTRY_CHARS * 4 + 1, |entry| {
        let Some(text) = entry.map(str::trim) else {
            return false;
        };
        if text.chars().count() > MAX_ENTRY_CHARS || seen.contains(text) || forbidden(text, extra) {
            return false;
        }
        let size = json!(text).to_string().len() + 1;
        if size > budget {
            return true;
        }
        budget -= size;
        seen.insert(text.to_owned());
        items.push(text.to_owned());
        items.len() == MAX_ENTRIES
    })?;
    verify(&file, path)?;
    Ok(json!({"entries":items}))
}

fn append(
    path: &Path,
    input: &str,
    extra: &dyn Fn(&str) -> bool,
    current: impl Fn() -> SessionResult<()>,
) -> SessionResult<Value> {
    let normalized = input.replace("\r\n", "\n");
    let text = normalized.trim();
    if forbidden(text, extra) {
        return Ok(json!({"ok":true,"remembered":false}));
    }
    current()?;
    let mut file = open(path, true)?.ok_or_else(|| io(()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if file.metadata().map_err(io)?.permissions().mode() & 0o7777 != 0o600 {
            file.set_permissions(fs::Permissions::from_mode(0o600))
                .map_err(io)?;
        }
    }
    let mut repeat = false;
    visit(&mut file, text.len() + 1, |entry| {
        repeat = entry == Some(text);
        true
    })?;
    current()?;
    verify(&file, path)?;
    if !repeat {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(io)?
            .as_secs();
        let mut block = format!("\n# {now}\n");
        for line in text.split('\n') {
            block.push('+');
            block.push_str(line);
            block.push('\n');
        }
        file.write_all(block.as_bytes()).map_err(io)?;
    }
    Ok(json!({"ok":true,"remembered":true}))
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
            || self.actor.subject.trim().is_empty()
            || !self.actor.capabilities.contains("session:submit")
            || !(self.same_owner)(&self.actor.subject)
        {
            return Err(denied());
        }
        if let Some(p) = params.get("profile") {
            let name = p.as_str().ok_or_else(invalid)?;
            if !name.is_empty() && !(self.profile_matches)(name, self.home) {
                return Err(AuthorityRefusal::new("profile_mismatch"));
            }
        }
        history_path(self.home)
    }
    pub fn list_history(&self, params: &Value) -> SessionResult<Value> {
        let path = self.path(params, false)?;
        let lock = history_lock(self.home)?;
        let _guard = lock.lock().map_err(io)?;
        list(&path, self.carries_credential)
    }
    pub fn add_history(&self, params: &Value) -> SessionResult<Value> {
        let text = params["text"].as_str().ok_or_else(invalid)?;
        let path = self.path(params, true)?;
        let lock = history_lock(self.home)?;
        let _guard = lock.lock().map_err(io)?;
        append(&path, text, self.carries_credential, || Ok(()))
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
