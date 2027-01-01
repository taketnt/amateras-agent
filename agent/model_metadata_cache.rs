//! Persistent context cache. JSON output is also a YAML 1.2 document.
use super::model_metadata_http::{is_offline, LocalEndpoint};
use serde_json::{json, Value};
use std::{
    collections::HashSet,
    fs::{self, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};

pub fn context_cache_path(home: &Path) -> PathBuf {
    home.join("context_length_cache.yaml")
}
fn invalid() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "unsupported context cache document",
    )
}
struct Remove(PathBuf);
impl Drop for Remove {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}
fn sibling(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}
pub fn locked_context_cache<T>(path: &Path, run: impl FnOnce() -> io::Result<T>) -> io::Result<T> {
    if let Some(dir) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(dir)?
    }
    let lock = sibling(path, ".lock");
    let start = Instant::now();
    loop {
        match OpenOptions::new().write(true).create_new(true).open(&lock) {
            Ok(file) => {
                let _cleanup = Remove(lock);
                drop(file);
                return run();
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                if start.elapsed() >= Duration::from_secs(5) {
                    return Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        "context cache lock timeout",
                    ));
                }
                thread::sleep(Duration::from_millis(25));
            }
            Err(e) => return Err(e),
        }
    }
}
fn scalar_key(s: &str) -> io::Result<String> {
    let s = s.trim();
    if s.starts_with('"') {
        return serde_json::from_str(s).map_err(|_| invalid());
    }
    if let Some(quoted) = s.strip_prefix('\'').and_then(|t| t.strip_suffix('\'')) {
        return Ok(quoted.replace("''", "'"));
    }
    if s.is_empty() || s.starts_with(['&', '!', '*', '[', '{']) {
        return Err(invalid());
    }
    Ok(s.into())
}
pub fn load_context_cache_document(path: &Path) -> io::Result<Value> {
    let raw = match fs::read_to_string(path) {
        Ok(s) => s,
        Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e),
    };
    let text = raw.trim_start_matches('\u{feff}');
    let mut doc = if let Ok(v) = serde_json::from_str::<Value>(text) {
        v
    } else {
        let mut result = json!({});
        let mut section = None;
        for line in text.lines() {
            let s = line.trim();
            if s.is_empty() || s.starts_with('#') || s == "---" {
                continue;
            }
            if !line.starts_with(' ') {
                let (key, rest) = s.split_once(':').ok_or_else(invalid)?;
                if !matches!(key, "context_lengths" | "bedrock_confirmed_v1")
                    || !matches!(rest.trim(), "" | "{}")
                {
                    return Err(invalid());
                }
                result[key] = json!({});
                section = Some(key);
            } else {
                let section = section.ok_or_else(invalid)?;
                let (key, value) = s.rsplit_once(": ").ok_or_else(invalid)?;
                let key = scalar_key(key)?;
                let value: Value = serde_json::from_str(value).map_err(|_| invalid())?;
                if !value.is_number() && !value.is_boolean() {
                    return Err(invalid());
                }
                result[section][key] = value;
            }
        }
        result
    };
    if !doc.is_object() {
        return Err(invalid());
    }
    for section in ["context_lengths", "bedrock_confirmed_v1"] {
        if doc[section].is_null() {
            doc[section] = json!({});
        }
        if !doc[section].is_object() {
            return Err(invalid());
        }
    }
    Ok(doc)
}
fn publish(path: &Path, doc: &Value) -> io::Result<()> {
    let tmp = sibling(path, &format!(".{}.tmp", std::process::id()));
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut f = options.open(&tmp)?;
    let _cleanup = Remove(tmp.clone());
    f.write_all(doc.to_string().as_bytes())?;
    f.sync_all()?;
    drop(f);
    fs::rename(tmp, path)
}
pub fn update_context_cache(
    path: &Path,
    mutate: impl FnOnce(&mut Value) -> bool,
) -> io::Result<bool> {
    locked_context_cache(path, || {
        let mut doc = load_context_cache_document(path)?;
        if !mutate(&mut doc) {
            return Ok(false);
        }
        if !doc["context_lengths"].is_object() {
            return Err(invalid());
        }
        if doc["bedrock_confirmed_v1"]
            .as_object()
            .is_some_and(|m| m.is_empty())
        {
            if let Some(obj) = doc.as_object_mut() {
                obj.remove("bedrock_confirmed_v1");
            }
        }
        publish(path, &doc)?;
        Ok(true)
    })
}
pub fn drop_context_cache_rows(path: &Path, stale: &HashSet<String>) -> io::Result<bool> {
    update_context_cache(path, |doc| {
        let mut changed = false;
        for section in ["context_lengths", "bedrock_confirmed_v1"] {
            if let Some(map) = doc[section].as_object_mut() {
                for k in stale {
                    changed |= map.remove(k).is_some();
                }
            }
        }
        changed
    })
}
fn stale(model: &str, cached: u64) -> bool {
    if cached <= 32768
        && (model.starts_with("kimi")
            || model.contains("moonshot")
            || model.starts_with("minimax")
            || model.contains("minimaxai/"))
    {
        return true;
    }
    if ["gpt-5.6-luna", "gpt-5.6-sol", "gpt-5.6-terra"]
        .iter()
        .any(|&s| model.contains(s))
    {
        return false;
    }
    [
        ("minimax-m3", 204800),
        ("grok-4.3", 256000),
        ("grok-4.6", 256000),
        ("grok-4.7", 256000),
        ("grok-4-fast", 256000),
        ("grok-4.20", 256000),
        ("claude-haiku-5", 200000),
        ("gpt-5.6", 400000),
        ("qwen3.6-plus", 131072),
        ("deepseek-flash", 128000),
        ("deepseek-v4.1-flash", 128000),
        ("deepseek-v4-flash", 128000),
        ("deepseek-v4-pro", 128000),
        ("deepseek-chat", 128000),
        ("deepseek-reasoner", 128000),
        ("muse-spark", 256000),
    ]
    .iter()
    .any(|&(k, limit)| model.contains(k) && cached <= limit)
}
pub fn validate_cached_context_length(
    model: &str,
    url: &str,
    cached: i64,
    probe: impl FnOnce(&LocalEndpoint, &str) -> Option<u64>,
) -> Option<u64> {
    let lower = model.to_lowercase();
    if cached <= 0 || stale(&lower, cached as u64) {
        return None;
    }
    let host = url
        .split_once("://")
        .and_then(|(_, rest)| rest.split(['/', ':', '?', '#']).next())
        .unwrap_or_default();
    if cached == 2000000 && host.eq_ignore_ascii_case("api.x.ai") && lower.contains("grok-4.20") {
        return None;
    }
    if !is_offline() {
        if let Ok(endpoint) = LocalEndpoint::parse(url) {
            if let Some(live) = probe(&endpoint, model).filter(|n| *n > 0) {
                return Some(live);
            }
        }
    }
    Some(cached as u64)
}
pub fn parse_context_limit_from_error(error: &str) -> Option<u64> {
    let lower = error.to_lowercase();
    let quota = ["quota", "rate limit", "per minute", "tpm", "output tokens"]
        .iter()
        .any(|&s| lower.contains(s));
    let words = lower
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '>')
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>();
    for i in 0..words.len() {
        let Ok(n) = words[i].parse::<u64>() else {
            continue;
        };
        if !(1024..=10_000_000).contains(&n) {
            continue;
        }
        let mut prev = &words[..i];
        if matches!(prev.last(), Some(&"is" | &"of")) {
            prev = &prev[..prev.len() - 1];
        }
        let next = words.get(i + 1).copied().unwrap_or_default();
        let context = ["length", "size", "window", "limit"]
            .iter()
            .any(|&w| prev.ends_with(&["context", w]))
            || prev.ends_with(&["max", "model", "len"])
            || prev.ends_with(&["maximum", "model", "length"]);
        if context {
            return Some(n);
        }
        if !quota
            && (matches!(prev.last(), Some(&"max" | &"maximum" | &"limit"))
                || prev.ends_with(&["up", "to"])
                || matches!(next, "context" | "limit" | "maximum" | "max")
                || prev.ends_with(&[">"]) && matches!(next, "token" | "tokens"))
        {
            return Some(n);
        }
    }
    None
}

pub const CONTEXT_CACHE_LOCK_TIMEOUT_SECONDS: f64 = 5.0;

crate::native::inputs::fields! {
    @module option_inputs;
    Document {
        bedrock_confirmed_v1 || {},
        context_lengths || {},
    }
}

crate::native::inputs::assign! {
    Document {
        set_bedrock_confirmed_v1 ["bedrock_confirmed_v1"],
    }
}
