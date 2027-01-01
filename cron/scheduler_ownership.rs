//! Runtime-lock ownership and per-profile ticker membership are independent.
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::Mutex,
};

/// Resolve existing parents even when the profile has just been removed.
fn key(path: &Path) -> Option<PathBuf> {
    let absolute = std::path::absolute(path).ok()?;
    let mut root = absolute.as_path();
    let mut rest = Vec::new();
    let mut resolved = loop {
        match root.canonicalize() {
            Ok(existing) => break existing,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                rest.push(root.file_name()?);
                root = root.parent()?;
            }
            Err(_) => return None,
        }
    };
    resolved.extend(rest.into_iter().rev());
    #[cfg(windows)]
    let resolved = PathBuf::from(resolved.to_str()?.to_lowercase());
    Some(resolved)
}

#[derive(Default)]
struct Ticked {
    homes: HashMap<PathBuf, PathBuf>,
    stores: HashMap<PathBuf, PathBuf>,
}
#[derive(Default)]
pub struct SchedulerOwnership(Mutex<Ticked>);

/// Drain the departed pools, forget only unshared store state, and retire
/// homes outside the membership lock.
pub trait Retirement {
    fn discard_parallel_pools(&self, keys: &HashSet<PathBuf>);
    fn forget_stores(&self, keys: &HashSet<PathBuf>);
    fn retire(&self, home: &Path);
}

impl SchedulerOwnership {
    pub fn register_ticked_homes<P: AsRef<Path>>(
        &self,
        homes: impl IntoIterator<Item = P>,
        retirement: &impl Retirement,
    ) {
        let mut new = Ticked::default();
        for home in homes {
            let path = home.as_ref();
            let Some(k) = key(path) else {
                continue;
            };
            if let Some(store) = key(&path.join("cron")) {
                new.stores.insert(k.clone(), store);
            }
            new.homes.insert(k, path.to_owned());
        }
        let (departed, stores, paths) = {
            let mut guard = self.0.lock().unwrap();
            let prev = std::mem::replace(&mut *guard, new);
            let departed: HashSet<_> = prev
                .homes
                .keys()
                .filter(|k| !guard.homes.contains_key(*k))
                .cloned()
                .collect();
            let active: HashSet<_> = guard.stores.values().collect();
            let stores = departed
                .iter()
                .filter_map(|k| prev.stores.get(k))
                .filter(|s| !active.contains(s))
                .cloned()
                .collect::<HashSet<_>>();
            let paths = departed
                .iter()
                .map(|k| prev.homes[k].clone())
                .collect::<Vec<_>>();
            (departed, stores, paths)
        };
        if !departed.is_empty() {
            retirement.discard_parallel_pools(&departed);
            retirement.forget_stores(&stores);
            for path in paths {
                retirement.retire(&path);
            }
        }
    }
    pub fn ticked_homes(&self) -> HashMap<PathBuf, PathBuf> {
        self.0.lock().unwrap().homes.clone()
    }
    pub fn serves_profile(&self, home: &Path) -> bool {
        key(home).is_some_and(|k| self.0.lock().is_ok_and(|g| g.homes.contains_key(&k)))
    }
    pub fn owns_cron_tick_for(&self, home: &Path, owns_runtime_lock: bool) -> bool {
        owns_runtime_lock && self.serves_profile(home)
    }
}

pub fn runs_a_job_of<'a>(
    home_key: &Path,
    running_jobs: impl IntoIterator<Item = &'a Path>,
    fire_owners: impl IntoIterator<Item = &'a Path>,
) -> bool {
    running_jobs
        .into_iter()
        .chain(fire_owners)
        .any(|p| p == home_key)
}

fn profile_label(home: &Path, default_home: &Path) -> Option<String> {
    if home
        .parent()
        .and_then(Path::file_name)
        .is_some_and(|s| s == "profiles")
    {
        let label = home.file_name()?.to_str()?;
        if label.len() <= 64
            && label.bytes().enumerate().all(|(i, c)| {
                c.is_ascii_lowercase() || c.is_ascii_digit() || i > 0 && matches!(c, b'-' | b'_')
            })
        {
            return Some(label.into());
        }
    }
    (key(default_home)?.as_path() == home).then(|| "default".to_owned())
}

pub fn record_serves_profile(
    record: &Value,
    home: &Path,
    process_home: &Path,
    default_home: &Path,
) -> bool {
    if !record.is_object() {
        return false;
    }
    let Some(target) = key(home) else {
        return false;
    };
    let declared = record["amateras_home"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .map_or(process_home, Path::new);
    let Some(declared) = key(declared) else {
        return false;
    };
    if declared == target {
        return true;
    }
    let Some(label) = profile_label(&target, default_home) else {
        return false;
    };
    record["served_profiles"]
        .as_array()
        .is_some_and(|profiles| profiles.iter().any(|s| s == &label))
}

pub struct GatewayProbe<'a> {
    pub owns_lock: bool,
    pub lock_active: bool,
    pub holder_pid: Option<u32>,
    pub record: &'a Value,
    pub stale: bool,
}
pub fn live_gateway_ticking<'a>(
    probe: GatewayProbe<'a>,
    home: &Path,
    process_home: &Path,
    default_home: &Path,
) -> Option<&'a Value> {
    if probe.owns_lock
        || !probe.lock_active
        || probe.stale
        || probe.record["pid"].as_u64()? != u64::from(probe.holder_pid?)
    {
        return None;
    }
    record_serves_profile(probe.record, home, process_home, default_home).then_some(probe.record)
}

/// A remote PID and a failed local probe are both inconclusive.
pub fn claim_owner_is_dead(
    claim: &Value,
    hostname: &str,
    pid_exists: impl FnOnce(u32) -> Option<bool>,
) -> bool {
    let Some(owner) = claim["adopted_by"]
        .as_str()
        .filter(|s| !s.is_empty())
        .or_else(|| claim["by"].as_str())
    else {
        return false;
    };
    let mut parts = owner.split(':');
    if parts.next() != Some(hostname) {
        return false;
    }
    let Some(pid) = parts
        .next()
        .filter(|s| s.bytes().all(|c| c.is_ascii_digit()))
        .and_then(|s| s.parse().ok())
    else {
        return false;
    };
    pid_exists(pid) == Some(false)
}

crate::native::inputs::fields! {
    @module result_inputs;
    Record {
        pid,
        served_profiles,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Claim {
        adopted_by_or_by ["adopted_by", "by"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Claim {
        adopted_by,
        by || "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn lock_and_profile_and_matching_pid_required() {
        let root = std::env::temp_dir();
        let home = root.join("profiles/alpha");
        let status = json!({"amateras_home":root,"pid":42,"served_profiles":["alpha"]});
        let probe = |pid| GatewayProbe {
            owns_lock: false,
            lock_active: true,
            holder_pid: Some(pid),
            record: &status,
            stale: false,
        };
        assert!(live_gateway_ticking(probe(42), &home, &root, &root).is_some());
        assert!(live_gateway_ticking(probe(41), &home, &root, &root).is_none());
        assert!(!record_serves_profile(
            &status,
            &root.join("profiles/beta"),
            &root,
            &root
        ));
    }
    #[test]
    fn only_known_dead_local_owner_releases_a_claim() {
        let claim = json!({"by":"abc:20","adopted_by":"def:21:x"});
        assert!(!claim_owner_is_dead(&claim, "abc", |_| panic!()));
        assert!(!claim_owner_is_dead(&claim, "def", |_| None));
        assert!(claim_owner_is_dead(&claim, "def", |pid| Some(pid != 21)));
    }
    #[cfg(unix)]
    #[test]
    fn departure_keeps_shared_cron_store() {
        use std::{
            cell::Cell,
            fs,
            hash::{BuildHasher, RandomState},
        };
        struct Cleanup(Cell<usize>);
        impl Retirement for Cleanup {
            fn discard_parallel_pools(&self, keys: &HashSet<PathBuf>) {
                assert_eq!(keys.len(), 1);
            }
            fn forget_stores(&self, keys: &HashSet<PathBuf>) {
                assert!(keys.is_empty());
            }
            fn retire(&self, _: &Path) {
                self.0.set(self.0.get() + 1);
            }
        }
        let root = std::env::temp_dir().join(format!(
            "aa-homes-{:x}",
            RandomState::new().hash_one("homes")
        ));
        let a = root.join("a");
        let b = root.join("b");
        fs::create_dir_all(a.join("cron")).unwrap();
        fs::create_dir(&b).unwrap();
        std::os::unix::fs::symlink(a.join("cron"), b.join("cron")).unwrap();
        let s = SchedulerOwnership::default();
        let cleanup = Cleanup(Cell::new(0));
        s.register_ticked_homes([&a, &b], &cleanup);
        assert!(s.owns_cron_tick_for(&a, true));
        s.register_ticked_homes([&b], &cleanup);
        assert!(!s.owns_cron_tick_for(&a, true));
        assert_eq!(cleanup.0.get(), 1);
        fs::remove_dir_all(root).unwrap();
    }
}
