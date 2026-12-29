//! Startup catalog recovery uses pre-verified snapshots. No download, install or platform activation.
use super::platform_registry::core_ships_platform;
pub use super::run_platform_reconcile::{plan_platform_changes, PlatformPlan, Prints};
use std::{
    collections::{BTreeSet, HashSet},
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, Instant},
};
pub const LOOK_DELAY_SECS: u64 = 15;
pub fn may_have_plugins(
    home: &Path,
    root: &Path,
    enabled_project: Option<&Path>,
    has_entrypoints: bool,
) -> bool {
    if has_entrypoints {
        return true;
    }
    let mut roots = vec![home.join("plugins"), root.join("plugins")];
    if let Some(project) = enabled_project {
        roots.push(project.join(".amateras/plugins"))
    }
    for path in roots {
        let entries = match std::fs::read_dir(path) {
            Ok(iter) => iter,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => return true,
        };
        for entry in entries {
            let Ok(entry) = entry else { return true };
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name == "__pycache__"
                || (name.starts_with('.') && entry.file_type().is_ok_and(|t| t.is_file()))
            {
                continue;
            }
            return true;
        }
    }
    false
}
#[derive(Default)]
struct Pending {
    owed: Vec<PathBuf>,
    sealed: bool,
    refresh_requested: bool,
}
#[derive(Default)]
pub struct CatalogStart {
    pending: Mutex<Pending>,
}
pub fn start_recovery(starting: bool) -> Option<CatalogStart> {
    starting.then(CatalogStart::default)
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecoveryAction {
    AwaitRecallSnapshot,
    RecoverFromDisk,
    Deferred,
}
impl CatalogStart {
    /// The caller may obtain one explicit refresh authorization for all eligible homes.
    pub fn refresh_recalls_before_load(
        &self,
        discovered: bool,
        installed: bool,
        fetch_allowed: bool,
    ) -> bool {
        let mut p = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        if p.sealed || p.refresh_requested || discovered || !installed || !fetch_allowed {
            return false;
        }
        p.refresh_requested = true;
        true
    }
    pub fn begin_catalog_download(
        &self,
        profiles: &[PathBuf],
        launch: &Path,
        skip: bool,
        eligible: impl Fn(&Path) -> bool,
    ) -> bool {
        if skip {
            return false;
        }
        let needs = if profiles.is_empty() {
            eligible(launch)
        } else {
            profiles.iter().any(|p| eligible(p))
        };
        self.refresh_recalls_before_load(false, needs, needs)
    }
    pub fn owe(&self, home: &Path) -> bool {
        let mut p = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        if p.sealed {
            return false;
        }
        if !p.owed.iter().any(|h| h == home) {
            p.owed.push(home.to_owned())
        }
        true
    }
    pub fn recover_in(
        &self,
        home: &Path,
        recall_check_required: bool,
        install_due: bool,
    ) -> RecoveryAction {
        if recall_check_required {
            return RecoveryAction::AwaitRecallSnapshot;
        }
        if !install_due && self.owe(home) {
            RecoveryAction::Deferred
        } else {
            RecoveryAction::RecoverFromDisk
        }
    }
    pub fn take(&self) -> Vec<PathBuf> {
        let mut p = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        p.sealed = true;
        std::mem::take(&mut p.owed)
    }
    pub fn start_owed_catalog_look(&self, ready: Instant) -> Option<CatalogLook> {
        let homes = self.take();
        (!homes.is_empty()).then(|| CatalogLook {
            due: ready + Duration::from_secs(LOOK_DELAY_SECS),
            homes,
        })
    }
}
pub struct CatalogLook {
    pub due: Instant,
    homes: Vec<PathBuf>,
}
pub struct ProfileSnapshot {
    pub profile: String,
    pub verified: bool,
    pub requested: BTreeSet<String>,
    pub installed: BTreeSet<String>,
    pub recalled: BTreeSet<String>,
}
#[derive(Default)]
pub struct LookResult {
    pub pending: Vec<(String, String)>,
    pub blocked: Vec<(String, String)>,
    pub failed: Vec<PathBuf>,
}
impl CatalogLook {
    /// Recheck membership after readiness. A failure in one profile cannot authorize a different profile.
    pub fn look_after_ready(
        &mut self,
        now: Instant,
        running: bool,
        mut current: impl FnMut(&Path) -> Result<Option<ProfileSnapshot>, ()>,
    ) -> Option<LookResult> {
        if !running {
            self.homes.clear();
            return None;
        }
        if now < self.due || self.homes.is_empty() {
            return None;
        }
        let mut result = LookResult::default();
        let mut seen = HashSet::new();
        for home in self.homes.drain(..) {
            let snap = match current(&home) {
                Ok(None) => continue,
                Ok(Some(v)) if v.verified && !v.profile.is_empty() => v,
                _ => {
                    result.failed.push(home);
                    continue;
                }
            };
            for platform in snap.requested.union(&snap.installed) {
                if !core_ships_platform(platform) || platform == "api_server" {
                    continue;
                }
                let key = (snap.profile.clone(), platform.clone());
                if !seen.insert(key.clone()) {
                    continue;
                }
                if snap.recalled.contains(platform) {
                    result.blocked.push(key)
                } else if !snap.installed.contains(platform) {
                    result.pending.push(key)
                }
            }
        }
        Some(result)
    }
}
