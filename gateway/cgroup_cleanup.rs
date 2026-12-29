//! Linux cgroup v2 inspection. Process termination is delegated to the service host.
use std::{
    fs,
    path::{Component, Path, PathBuf},
};
pub fn own_cgroup_path() -> Option<PathBuf> {
    let raw = fs::read_to_string("/proc/self/cgroup").ok()?;
    let name = raw
        .trim_start_matches('\u{feff}')
        .lines()
        .find_map(|line| line.strip_prefix("0::"))?
        .trim();
    let relative = Path::new(name).strip_prefix("/").ok()?;
    if relative
        .components()
        .any(|p| !matches!(p, Component::Normal(_)))
    {
        return None;
    }
    Some(Path::new("/sys/fs/cgroup").join(relative))
}
fn read_cgroup_pids(dir: &Path) -> std::io::Result<Vec<u32>> {
    Ok(fs::read_to_string(dir.join("cgroup.procs"))?
        .lines()
        .filter_map(|s| s.trim().parse().ok())
        .filter(|p| *p > 1 && *p != std::process::id())
        .collect())
}
pub fn parent_is_systemd() -> bool {
    let Ok(stat) = fs::read_to_string("/proc/self/stat") else {
        return false;
    };
    let Some(pid) = stat
        .rsplit_once(')')
        .and_then(|(_, fields)| fields.split_whitespace().nth(1))
        .and_then(|v| v.parse::<u32>().ok())
    else {
        return false;
    };
    fs::read_to_string(format!("/proc/{pid}/comm")).is_ok_and(|s| s.trim() == "systemd")
}
pub fn cleanup_candidates(mut is_gateway: impl FnMut(u32) -> Option<bool>) -> Option<Vec<u32>> {
    if !parent_is_systemd() {
        return None;
    }
    let dir = own_cgroup_path()?;
    if dir == Path::new("/sys/fs/cgroup") {
        return None;
    }
    let prior = read_cgroup_pids(&dir).ok()?;
    if prior.iter().any(|p| is_gateway(*p) != Some(false)) {
        return None;
    }
    let fresh = read_cgroup_pids(&dir).ok()?;
    if fresh
        .iter()
        .any(|p| !prior.contains(p) || is_gateway(*p) != Some(false))
    {
        return None;
    }
    Some(fresh)
}
