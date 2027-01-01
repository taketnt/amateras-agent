//! Read-only Linux memory accounting. Inputs may be supplied from a sandbox snapshot.
use serde_json::Value;
const MIB: u64 = 1024 * 1024;
pub const DEFAULT_MIN_FREE_MB: u64 = 1536;
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct MemoryInfo {
    pub available_mb: Option<u64>,
    pub limit_mb: Option<u64>,
}
pub fn memory_info(read: impl Fn(&str) -> Option<String>) -> MemoryInfo {
    let num = |path: &str| {
        read(path)?
            .trim_start_matches('\u{feff}')
            .trim()
            .parse::<u64>()
            .ok()
    };
    let field = |path: &str, key: &str| {
        read(path)?
            .trim_start_matches('\u{feff}')
            .lines()
            .find_map(|s| {
                let mut parts = s.split_whitespace();
                if parts.next()? != key {
                    return None;
                }
                parts.next()?.parse::<u64>().ok()
            })
    };
    let mem = read("/proc/meminfo").unwrap_or_default();
    let host = |key: &str| {
        mem.trim_start_matches('\u{feff}').lines().find_map(|s| {
            let (name, rest) = s.split_once(':')?;
            if name != key {
                return None;
            }
            rest.split_whitespace()
                .next()?
                .parse::<u64>()
                .ok()?
                .checked_mul(1024)
        })
    };
    let mut limit = num("/sys/fs/cgroup/memory.max");
    let mut usage = num("/sys/fs/cgroup/memory.current");
    let cache = if limit.is_none() && usage.is_none() {
        limit = num("/sys/fs/cgroup/memory/memory.limit_in_bytes").filter(|v| *v < (1u64 << 60));
        usage = num("/sys/fs/cgroup/memory/memory.usage_in_bytes");
        field("/sys/fs/cgroup/memory/memory.stat", "total_inactive_file")
    } else {
        field("/sys/fs/cgroup/memory.stat", "inactive_file")
    };
    let group = limit
        .zip(usage)
        .map(|(l, u)| l.saturating_sub(u.saturating_sub(cache.unwrap_or_default())));
    MemoryInfo {
        available_mb: host("MemAvailable")
            .into_iter()
            .chain(group)
            .min()
            .map(|n| n / MIB),
        limit_mb: limit.or_else(|| host("MemTotal")).map(|n| n / MIB),
    }
}
pub fn min_free_mb(cfg: &Value) -> u64 {
    let value = &cfg["bot_desktop"]["min_free_memory_mb"];
    value
        .as_i64()
        .or_else(|| value.as_str()?.trim().parse().ok())
        .map(|v| v.max(0) as u64)
        .unwrap_or(DEFAULT_MIN_FREE_MB)
}
pub fn tight_headroom_mb(floor: u64) -> u64 {
    floor.saturating_add(floor / 3)
}
pub fn memory_blocker(info: MemoryInfo, need: u64) -> Option<String> {
    let available = info.available_mb.filter(|v| *v < need)?;
    let limit = info
        .limit_mb
        .filter(|n| *n > 0)
        .map(|n| format!(" of {n} MB"))
        .unwrap_or_default();
    Some(format!("Not enough free memory for a desktop: {available} MB available{limit}, {need} MB needed (bot_desktop.min_free_memory_mb)"))
}
crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    MemoryInfo {
        available_mb,
        limit_mb,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Info {
        mem_available ["MemAvailable"],
        mem_total ["MemTotal"],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn inactive_files_are_reclaimable() {
        let info = memory_info(|p| match p {
            "/proc/meminfo" => Some("MemAvailable: 5120 kB".into()),
            "/sys/fs/cgroup/memory.max" => Some((8 * MIB).to_string()),
            "/sys/fs/cgroup/memory.current" => Some((7 * MIB).to_string()),
            "/sys/fs/cgroup/memory.stat" => Some(format!("inactive_file {}", 2 * MIB)),
            _ => None,
        });
        assert_eq!(info.available_mb, Some(3));
        assert!(memory_blocker(info, 3).is_none());
        assert!(memory_blocker(info, 4).is_some());
    }
}
