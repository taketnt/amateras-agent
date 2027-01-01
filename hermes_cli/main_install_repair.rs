//! Startup diagnostics and approved recovery of Windows launchers.
use super::_install_repair::normalize_windows_path;
use serde_json::Value;
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

pub const QUARANTINE_GRACE_MS: u64 = 900_000;
pub const UPDATE_REEXEC_ENV: &str = "AMATERAS_UPDATE_REEXEC";

pub fn update_marker_path(root: &Path) -> PathBuf {
    root.join(".update-incomplete")
}
pub fn lazy_refresh_marker_path(root: &Path) -> PathBuf {
    root.join(".lazy-refresh-incomplete")
}
pub fn resolve_update_branch(branch: Option<&str>) -> &str {
    branch
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("main")
}

pub fn is_windows_npm_path(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    lower.contains('\\')
        || [".exe", ".cmd", ".bat"].iter().any(|s| lower.ends_with(*s))
        || lower
            .strip_prefix("/mnt/")
            .and_then(|s| s.split('/').next())
            .is_some_and(|s| s.len() == 1 && s.as_bytes()[0].is_ascii_alphabetic())
}

pub fn quarantine_stamp_ms(name: &str) -> Option<u64> {
    let (original, stamp) = name.rsplit_once(".old.")?;
    if !original.ends_with(".exe") || !stamp.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    stamp.parse().ok()
}

pub fn exe_shims(dir: &str) -> Vec<String> {
    [
        "amateras",
        "amateras-agent",
        "amateras-acp",
        "amateras-gateway",
    ]
    .iter()
    .map(|name| format!(r"{}\{name}.exe", dir.trim_end_matches(['\\', '/'])))
    .collect()
}

fn normalize_pending(path: &str) -> String {
    let raw = path.trim_start_matches('!');
    normalize_windows_path(raw.strip_prefix("\\??\\").unwrap_or(raw))
}

pub fn filter_pending_shim_renames(entries: &[String], shims: &[String]) -> (Vec<String>, usize) {
    let names: BTreeSet<_> = shims.iter().map(|s| normalize_pending(s)).collect();
    let mut kept = Vec::new();
    let mut removed = 0;
    for pair in entries.chunks(2) {
        let source = normalize_pending(&pair[0]);
        if pair.len() == 2
            && names.contains(&source)
            && normalize_pending(&pair[1]).starts_with(&format!("{source}.old."))
        {
            removed += 1;
        } else {
            kept.extend_from_slice(pair);
        }
    }
    (kept, removed)
}

pub trait RepairHost {
    /// Only act in this installation's verified launcher directory under the update lock.
    fn exclusive_and_idle(&self) -> bool;
    fn approved(&self, action: &str, target: &str) -> bool;
    fn verified_original(&self, original: &str) -> Option<bool>;
    fn restore_if_absent(&mut self, original: &str, stale: &str) -> bool;
    fn remove_owned_duplicate(&mut self, original: &str, stale: &str) -> bool;
    fn write_pending_if_unchanged(&mut self, old: &[String], next: &[String]) -> bool;
}

pub fn cleanup_pending_shim_renames(
    host: &mut impl RepairHost,
    dir: &str,
    entries: &[String],
) -> usize {
    let (next, count) = filter_pending_shim_renames(entries, &exe_shims(dir));
    if count > 0
        && host.exclusive_and_idle()
        && host.approved("repair-pending-renames", dir)
        && host.write_pending_if_unchanged(entries, &next)
    {
        count
    } else {
        0
    }
}

pub fn cleanup_quarantined_exes(
    host: &mut impl RepairHost,
    dir: &str,
    stale: &[String],
    now_ms: u64,
) -> Vec<String> {
    let shims: BTreeSet<_> = exe_shims(dir)
        .iter()
        .map(|p| normalize_windows_path(p))
        .collect();
    let mut candidates: Vec<_> = stale
        .iter()
        .filter_map(|s| Some((quarantine_stamp_ms(s)?, s)))
        .collect();
    candidates.sort_unstable_by(|a, b| b.0.cmp(&a.0));
    let mut fixed = Vec::new();
    for (stamp, path) in candidates {
        let Some((original, _)) = path.rsplit_once(".old.") else {
            continue;
        };
        if !shims.contains(&normalize_windows_path(original)) || !host.exclusive_and_idle() {
            continue;
        }
        let ok = match host.verified_original(original) {
            Some(false) => {
                host.approved("restore-launcher", path) && host.restore_if_absent(original, path)
            }
            Some(true) if now_ms.saturating_sub(stamp) >= QUARANTINE_GRACE_MS => {
                host.approved("remove-duplicate", path)
                    && host.remove_owned_duplicate(original, path)
            }
            _ => false,
        };
        if ok {
            fixed.push(path.to_owned());
        }
    }
    fixed
}

pub fn configured_features_missing_deps(
    config: &Value,
    available: impl Fn(&str) -> bool,
) -> Vec<&'static str> {
    let mut missing = Vec::new();
    for key in ["slack", "a2a", "teams", "google_chat", "line"] {
        if config["platforms"][key]["enabled"] == true && !available(key) {
            missing.push(key);
        }
    }
    if config["mcp_servers"]
        .as_object()
        .is_some_and(|m| !m.is_empty())
        && !available("mcp")
    {
        missing.push("mcp");
    }
    missing
}

pub const QUARANTINE_GRACE_SECONDS: usize = 15 * 60;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_owned_pending_renames_are_filtered() {
        let entries: Vec<String> = [
            r"\??\C:\bin\amateras.exe",
            r"!\??\C:\bin\amateras.exe.old.17",
            "other",
            "replacement",
            "unpaired",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect();
        let (kept, n) = filter_pending_shim_renames(&entries, &exe_shims(r"c:\bin"));
        assert_eq!(n, 1);
        assert_eq!(kept, ["other", "replacement", "unpaired"]);
    }

    #[test]
    fn guard_runtime_choice_and_timestamp() {
        assert!(is_windows_npm_path("/mnt/c/bin/npm"));
        assert!(!is_windows_npm_path("/usr/bin/npm"));
        assert_eq!(quarantine_stamp_ms("amateras.exe.old.55"), Some(55));
        assert_eq!(resolve_update_branch(Some("   ")), "main");
    }
}
