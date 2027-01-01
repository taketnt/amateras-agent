//! Read-only memory accounting and deterministic LRU selection.
use serde_json::Value;
use std::{
    fs,
    path::{Component, Path, PathBuf},
};
pub struct AgentCacheBounds {
    pub max_size: Option<usize>,
    pub idle_ttl_secs: Option<f64>,
    pub memory_high_mb: Option<usize>,
    pub max_evictions_per_pass: usize,
    pub protect_recent: usize,
}
fn positive(v: &Value) -> Option<usize> {
    v.as_u64()
        .and_then(|n| n.try_into().ok())
        .or_else(|| v.as_str()?.trim().parse().ok())
        .filter(|n| *n > 0)
}
fn own() -> Option<PathBuf> {
    let c = fs::read_to_string("/proc/self/cgroup").ok()?;
    let path = Path::new(c.lines().find_map(|l| l.strip_prefix("0::/"))?);
    if path.as_os_str().is_empty()
        || path
            .components()
            .any(|c| !matches!(c, Component::Normal(_)))
    {
        return None;
    }
    Some(Path::new("/sys/fs/cgroup").join(path))
}
fn limit(path: &Path) -> Option<u64> {
    fs::read_to_string(path)
        .ok()?
        .trim()
        .parse()
        .ok()
        .filter(|n| *n > 0 && *n < 1u64 << 62)
}
fn cap(root: &Path) -> Option<u64> {
    ["memory.high", "memory.max"]
        .iter()
        .find_map(|p| limit(&root.join(p)))
}
fn field(path: &Path, key: &str) -> Option<u64> {
    fs::read_to_string(path).ok()?.lines().find_map(|l| {
        let mut it = l.split_whitespace();
        if it.next()? != key {
            return None;
        }
        it.next()?.parse().ok()
    })
}
pub fn resolve_memory_high_mb(value: &Value) -> Option<usize> {
    if value != true
        && !value
            .as_str()
            .is_some_and(|s| s.trim().eq_ignore_ascii_case("auto"))
    {
        return positive(value);
    }
    let bytes = own()
        .as_deref()
        .and_then(cap)
        .or_else(|| cap(Path::new("/sys/fs/cgroup")))
        .or_else(|| limit(Path::new("/sys/fs/cgroup/memory/memory.limit_in_bytes")))
        .or_else(|| field(Path::new("/proc/meminfo"), "MemTotal:")?.checked_mul(1024))?;
    let budget = (bytes as f64 * 0.65 / 1048576.0) as usize;
    (budget >= 512).then_some(budget)
}
pub fn read_anon_rss_mb() -> Option<u64> {
    let anon = own()
        .filter(|p| cap(p).is_some())
        .and_then(|p| field(&p.join("memory.stat"), "anon"))
        .filter(|n| *n > 0);
    if let Some(n) = anon {
        return Some(n >> 20);
    }
    field(Path::new("/proc/self/status"), "RssAnon:").map(|n| n >> 10)
}
pub fn resolve_agent_cache_bounds(config: &Value) -> AgentCacheBounds {
    let s = &config["agent"]["agent_cache"];
    let ttl = &s["idle_ttl_secs"];
    AgentCacheBounds {
        max_size: positive(&s["max_size"]),
        idle_ttl_secs: ttl
            .as_f64()
            .or_else(|| ttl.as_str()?.parse().ok())
            .filter(|x| x.is_finite() && *x > 0.0),
        memory_high_mb: resolve_memory_high_mb(
            s.get("memory_high_mb").unwrap_or(&Value::Bool(true)),
        ),
        max_evictions_per_pass: positive(&s["max_evictions_per_pass"]).unwrap_or(16),
        protect_recent: if s["protect_recent"] == 0 {
            0
        } else {
            positive(&s["protect_recent"]).unwrap_or(8)
        },
    }
}
pub fn transcript_persistence_caught_up(messages: &Value, flushed: &Value) -> bool {
    messages
        .as_array()
        .zip(flushed.as_u64())
        .is_some_and(|(v, n)| n >= v.len() as u64)
}
pub fn plan_pressure_evictions<T>(
    entries: &[T],
    mut eligible: impl FnMut(&T) -> bool,
    max: usize,
    protect: usize,
) -> Vec<&T> {
    entries[..entries.len() - protect.min(entries.len() / 2)]
        .iter()
        .filter(|e| eligible(e))
        .take(max)
        .collect()
}

crate::hermes_cli::config::readers! {
    Config {
        agent_agent_cache ["agent", "agent_cache"],
    }
}

pub fn matches_off_words(value: &str) -> bool {
    matches!(value, "" | "off" | "none" | "false" | "disabled")
}

pub const AUTO_BUDGET_FRACTION: f64 = 0.65;
pub const AUTO_BUDGET_FLOOR_MB: usize = 512;
pub const DEFAULT_MAX_EVICTIONS_PER_PASS: usize = 16;
pub const DEFAULT_PROTECT_RECENT: usize = 8;
pub const BYTES_PER_MB: usize = 1024 * 1024;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Config {
        agent || {},
    }
    Section {
        idle_ttl_secs,
        max_evictions_per_pass,
        max_size,
        memory_high_mb => "auto",
        protect_recent,
    }
}
