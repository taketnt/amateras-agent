//! Resource settings from explicit configuration and caller-supplied OS capabilities.
use serde_json::Value;

pub const DEFAULT_NOFILE_SOFT_LIMIT: u64 = 4096;
pub const DEFAULT_MALLOC_ARENA_MAX: u64 = 4;
pub const DEFAULT_DISK_RESERVE_MB: u64 = 16;

fn runtime_int(config: &Value, key: &str, default: u64) -> Option<u64> {
    let Some(runtime) = config.as_object()?.get("runtime") else {
        return Some(default);
    };
    match runtime.as_object()?.get(key) {
        None => Some(default),
        Some(v) => v.as_u64().filter(|n| *n > 0),
    }
}

pub fn configured_nofile_soft_limit(config: &Value) -> Option<u64> {
    runtime_int(config, "nofile_soft_limit", DEFAULT_NOFILE_SOFT_LIMIT)
}

pub fn configured_disk_reserve_mb(config: &Value) -> u64 {
    runtime_int(config, "disk_reserve_mb", DEFAULT_DISK_RESERVE_MB).unwrap_or(0)
}

/// None represents an infinite limit. The hard limit is never changed.
pub fn apply_nofile_soft_limit(
    config: &Value,
    soft: Option<u64>,
    hard: Option<u64>,
    set: impl FnOnce(u64, Option<u64>) -> bool,
) -> bool {
    let (Some(old), Some(target)) = (soft, configured_nofile_soft_limit(config)) else {
        return false;
    };
    let new = target.min(hard.unwrap_or(u64::MAX));
    new > old && set(new, hard)
}

pub fn arena_max_setting<'a>(
    tunables: Option<&'a str>,
    fallback: Option<&'a str>,
) -> Option<&'a str> {
    tunables
        .unwrap_or_default()
        .split(':')
        .find_map(|s| s.strip_prefix("glibc.malloc.arena_max="))
        .or(fallback)
}

pub fn malloc_arena_max(
    config: &Value,
    current: Option<&str>,
    launched: Option<Option<&str>>,
) -> Option<i32> {
    let initial = launched.unwrap_or(current);
    if initial.is_some() && (current.is_none() || current == initial) {
        return None;
    }
    let n = match current {
        Some(s) => s.trim().parse::<i32>().ok()?,
        None => i32::try_from(runtime_int(
            config,
            "malloc_arena_max",
            DEFAULT_MALLOC_ARENA_MAX,
        )?)
        .ok()?,
    };
    (n > 0).then_some(n)
}

pub fn apply_malloc_arena_max(
    config: &Value,
    current: Option<&str>,
    launched: Option<Option<&str>>,
    glibc_mallopt: impl FnOnce(i32, i32) -> bool,
) -> bool {
    malloc_arena_max(config, current, launched).is_some_and(|n| glibc_mallopt(-8, n))
}

pub fn server_process_argv(mut argv: &[&str]) -> bool {
    while let Some(&arg) = argv.first() {
        if arg == "--" {
            argv = &argv[1..];
            break;
        }
        if !arg.starts_with('-') {
            break;
        }
        let value = matches!(
            arg,
            "--profile"
                | "-p"
                | "--model"
                | "-m"
                | "--provider"
                | "--toolsets"
                | "--config"
                | "--resume"
                | "-r"
        );
        argv = &argv[if value && argv.len() > 1 { 2 } else { 1 }..];
    }
    match argv {
        ["serve" | "dashboard", ..] | ["gateway"] => true,
        ["gateway", sub, ..] => *sub == "run" || sub.starts_with('-'),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn limits_only_raise_and_respect_startup() {
        let cfg = json!({});
        assert!(apply_nofile_soft_limit(
            &cfg,
            Some(10),
            Some(512),
            |s, h| s == 512 && h == Some(512)
        ));
        assert!(!apply_nofile_soft_limit(&cfg, None, None, |_, _| panic!()));
        assert_eq!(
            configured_nofile_soft_limit(&json!({"runtime":{"nofile_soft_limit":false}})),
            None
        );
        assert_eq!(malloc_arena_max(&cfg, Some("8"), None), None);
        assert_eq!(malloc_arena_max(&cfg, Some("8"), Some(None)), Some(8));
        assert!(server_process_argv(&[
            "--profile",
            "test",
            "gateway",
            "run"
        ]));
        assert!(!server_process_argv(&["gateway", "status"]));
    }
}
