//! Explicit checkpoint retention and cleanup. Automatic sweeps never remove orphans.
use super::{
    manager::{ref_name, store_path},
    pruning::{dir_size, store_lock, Git, Pruner, GIT_TIMEOUT},
};
use serde_json::{json, Value};
use std::{
    collections::HashSet,
    fs, io,
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

const MB: u64 = 1 << 20;

fn modified(path: &Path) -> f64 {
    fs::symlink_metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0., |d| d.as_secs_f64())
}
fn newest(path: &Path) -> io::Result<f64> {
    let mut newest_time: f64 = 0.;
    for entry in fs::read_dir(path)? {
        let entry = entry?;
        newest_time = newest_time.max(modified(&entry.path()));
        if entry.file_type()?.is_dir() {
            newest_time = newest_time.max(newest(&entry.path())?);
        }
    }
    Ok(newest_time)
}
fn directories(base: &Path) -> io::Result<Vec<PathBuf>> {
    if !base.try_exists()? {
        return Ok(Vec::new());
    }
    if !base.symlink_metadata()?.is_dir() {
        return Err(io::Error::other("Invalid checkpoint directory"));
    }
    let mut dirs = Vec::new();
    for entry in fs::read_dir(base)? {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            dirs.push(entry.path());
        }
    }
    dirs.sort();
    Ok(dirs)
}
fn legacy(path: &Path) -> bool {
    path.file_name()
        .and_then(|s| s.to_str())
        .is_some_and(|s| s.starts_with("legacy-"))
}
fn projects(store: &Path) -> io::Result<Vec<Value>> {
    let mut projects = Vec::new();
    let dir = store.join("projects");
    if !dir.try_exists()? {
        return Ok(projects);
    }
    if !dir.symlink_metadata()?.is_dir() {
        return Err(io::Error::other("Invalid project index"));
    }
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if !entry.file_type()?.is_file() {
            continue;
        }
        let Some(key) = path
            .file_name()
            .and_then(|s| s.to_str())
            .and_then(|s| s.strip_suffix(".json"))
        else {
            continue;
        };
        if key.is_empty() || !key.bytes().all(|b| b.is_ascii_hexdigit()) {
            continue;
        }
        let Ok(raw) = fs::read_to_string(&path) else {
            continue;
        };
        let Ok(mut meta) = serde_json::from_str::<Value>(raw.trim_start_matches('\u{feff}')) else {
            continue;
        };
        if meta.is_object() {
            meta["_hash"] = key.into();
            projects.push(meta);
        }
    }
    Ok(projects)
}
fn workdir(path: &Path) -> io::Result<Option<String>> {
    let marker = path.join("AMATERAS_WORKDIR");
    match marker.symlink_metadata() {
        Ok(m) if m.is_file() => Ok(Some(
            fs::read_to_string(marker)?
                .trim_start_matches('\u{feff}')
                .trim()
                .into(),
        )),
        Ok(_) => Err(io::Error::other("Invalid workdir marker")),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

pub fn workdir_is_observably_gone(
    path: &Path,
    identity: Option<(u64, u64)>,
    require_identity: bool,
) -> bool {
    if !matches!(path.try_exists(), Ok(false)) || !path.is_absolute() {
        return false;
    }
    let Some(parent) = path.parent() else {
        return false;
    };
    let Ok(meta) = parent.metadata() else {
        return false;
    };
    if !meta.is_dir() || require_identity && identity.is_none() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if identity.is_some_and(|id| id != (meta.dev(), meta.ino())) {
            return false;
        }
    }
    #[cfg(not(unix))]
    if identity.is_some() {
        return false;
    }
    match fs::read_dir(parent).map(|mut it| it.next()) {
        Ok(Some(Ok(_))) => return true,
        Ok(None) => (),
        _ => return false,
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        parent
            .parent()
            .is_none_or(|p| p.metadata().is_ok_and(|m| m.dev() != meta.dev()))
    }
    #[cfg(not(unix))]
    {
        false
    }
}

#[derive(Clone)]
pub struct Retention {
    pub retention_days: u64,
    pub delete_orphans: bool,
    pub max_total_size_mb: u64,
    pub orphan_allowlist: Option<HashSet<String>>,
}
impl Default for Retention {
    fn default() -> Self {
        Self {
            retention_days: 7,
            delete_orphans: true,
            max_total_size_mb: 0,
            orphan_allowlist: None,
        }
    }
}
impl Retention {
    fn permits(&self, key: &str) -> bool {
        self.delete_orphans
            && self
                .orphan_allowlist
                .as_ref()
                .is_none_or(|set| set.contains(key))
    }
}

#[derive(Default, Debug)]
pub struct PruneResult {
    pub scanned: u64,
    pub deleted_orphan: u64,
    pub deleted_stale: u64,
    pub errors: u64,
    pub bytes_freed: u64,
}
impl PruneResult {
    pub fn as_json(&self) -> Value {
        json!({"scanned":self.scanned,"deleted_orphan":self.deleted_orphan,"deleted_stale":self.deleted_stale,
            "errors":self.errors,"bytes_freed":self.bytes_freed})
    }
    fn removed(&mut self, orphan: bool) {
        if orphan {
            self.deleted_orphan += 1;
        } else {
            self.deleted_stale += 1;
        }
    }
}

pub struct Maintenance<'a> {
    pub base: &'a Path,
    pub git: &'a dyn Git,
    /// Optional platform sweep with process-liveness checks, run only under the lease.
    pub clear_stale_tmp_packs: Option<fn(&Path) -> io::Result<()>>,
}

impl<'a> Maintenance<'a> {
    pub fn new(base: &'a Path, git: &'a dyn Git) -> Self {
        Self {
            base,
            git,
            clear_stale_tmp_packs: None,
        }
    }

    pub fn prune_checkpoints(&self, policy: &Retention, now: f64) -> PruneResult {
        let mut out = PruneResult::default();
        if self.sweep(policy, now, &mut out).is_err() {
            out.errors += 1;
        }
        out
    }

    fn sweep(&self, policy: &Retention, now: f64, out: &mut PruneResult) -> io::Result<()> {
        let base = self.base;
        if !base.try_exists()? {
            return Ok(());
        }
        let _lease = store_lock(base)?;
        let size_before = dir_size(base)?;
        let cutoff = if policy.retention_days == 0 {
            0.
        } else {
            now - policy.retention_days as f64 * 86400.
        };
        let store = store_path(base);
        for dir in directories(base)? {
            if dir == store {
                continue;
            }
            let orphan;
            let age;
            if legacy(&dir) {
                orphan = false;
                age = modified(&dir);
            } else if dir.join("HEAD").is_file() {
                out.scanned += 1;
                orphan = policy.permits(&dir.to_string_lossy())
                    && match workdir(&dir) {
                        Ok(None) => true,
                        Ok(Some(s)) => workdir_is_observably_gone(Path::new(&s), None, false),
                        Err(_) => false,
                    };
                age = if !orphan && cutoff > 0. {
                    newest(&dir)?
                } else {
                    0.
                };
            } else {
                continue;
            }
            if !(orphan || age > 0. && age < cutoff) {
                continue;
            }
            let size = dir_size(&dir)?;
            if fs::remove_dir_all(&dir).is_ok() {
                out.bytes_freed += size;
                out.removed(orphan);
            } else {
                out.errors += 1;
            }
        }
        if store.is_symlink() {
            return Err(io::Error::other("Invalid checkpoint store"));
        }
        if store.join("HEAD").is_file() {
            if let Some(sweep) = self.clear_stale_tmp_packs {
                sweep(&store)?;
            }
            for meta in projects(&store)? {
                out.scanned += 1;
                let key = meta["_hash"].as_str().unwrap();
                let work = meta["workdir"].as_str().unwrap_or_default();
                let identity = meta["workdir_parent_dev"]
                    .as_u64()
                    .zip(meta["workdir_parent_ino"].as_u64());
                let orphan = policy.permits(key)
                    && (work.is_empty()
                        || workdir_is_observably_gone(Path::new(work), identity, true));
                let touch = meta["last_touch"]
                    .as_f64()
                    .or_else(|| meta["last_touch"].as_str()?.parse().ok())
                    .unwrap_or(0.);
                if !(orphan || touch > 0. && touch < cutoff) {
                    continue;
                }
                self.git.run(
                    Some(&store),
                    base,
                    &["update-ref", "-d", &ref_name(key)],
                    &[],
                    GIT_TIMEOUT,
                )?;
                let indexes = store.join("indexes");
                if !indexes.is_symlink() {
                    let _ = fs::remove_file(indexes.join(key));
                }
                let _ = fs::remove_file(store.join("projects").join(format!("{key}.json")));
                out.removed(orphan);
            }
            let pruner = Pruner::new(self.git, &store, base);
            if out.deleted_orphan + out.deleted_stale > 0 || pruner.gc_pending() {
                pruner.reclaim()?;
            }
            if !pruner.enforce_size(policy.max_total_size_mb.saturating_mul(MB))? {
                out.errors += 1;
            }
        }
        out.bytes_freed = out
            .bytes_freed
            .max(size_before.saturating_sub(dir_size(base)?));
        Ok(())
    }

    pub fn maybe_auto_prune_checkpoints(
        &self,
        policy: &Retention,
        now: f64,
        interval_hours: u64,
    ) -> Value {
        let marker = self.base.join(".last_prune");
        if self.base.is_dir() && !self.base.is_symlink() && !marker.is_symlink() {
            let stamp = fs::read_to_string(&marker)
                .ok()
                .and_then(|s| s.trim_start_matches('\u{feff}').trim().parse::<f64>().ok());
            if stamp.is_some_and(|last| now - last < interval_hours as f64 * 3600.) {
                return json!({"skipped":true});
            }
            let _ = fs::write(marker, now.to_string());
        }
        json!({"skipped":false, "result":self.prune_checkpoints(policy, now).as_json()})
    }
    pub fn auto_prune_from_config(&self, config: &Value, now: f64) -> Value {
        let cfg = &config["checkpoints"];
        if cfg["auto_prune"] != true {
            return json!({"skipped":true});
        }
        let number = |key: &str, default: u64| -> Option<u64> {
            match cfg.get(key) {
                None => Some(default),
                Some(v) => v.as_u64().or_else(|| v.as_str()?.parse().ok()),
            }
        };
        let (Some(days), Some(hours), Some(limit)) = (
            number("retention_days", 7),
            number("min_interval_hours", 24),
            number("max_total_size_mb", 500),
        ) else {
            return json!({"skipped":true,"error":"Invalid checkpoint policy"});
        };
        self.maybe_auto_prune_checkpoints(
            &Retention {
                retention_days: days,
                delete_orphans: false,
                max_total_size_mb: limit,
                orphan_allowlist: None,
            },
            now,
            hours,
        )
    }
    pub fn checkpoint_footprint_notice(&self, config: &Value) -> Option<String> {
        let cfg = &config["checkpoints"];
        if cfg["enabled"] != true {
            return None;
        }
        let cap = cfg["max_total_size_mb"].as_u64().unwrap_or(500);
        if cap == 0 {
            return None;
        }
        let size = dir_size(self.base).ok()?;
        if size < cap.saturating_mul(MB) {
            return None;
        }
        let store = store_path(self.base);
        let count = if store.join("HEAD").is_file() {
            projects(&store).ok()?.len()
        } else {
            0
        };
        Some(format!("Filesystem checkpoints (/rollback) use {:.1} MiB across {count} project(s), at or above the {cap} MB cap. One snapshot per project is always kept. Reduce checkpoints.retention_days or disable checkpoints.enabled.",size as f64 / MB as f64))
    }

    pub fn store_status(&self) -> io::Result<Value> {
        let store = store_path(self.base);
        if store.is_symlink() {
            return Err(io::Error::other("Invalid checkpoint store"));
        }
        let mut current = Vec::new();
        let mut old = Vec::new();
        let mut archives = Vec::new();
        let mut legacy_size = 0u64;
        if store.join("HEAD").is_file() {
            for meta in projects(&store)? {
                let key = meta["_hash"].as_str().unwrap();
                let work = meta["workdir"].as_str().unwrap_or_default();
                let count = self
                    .git
                    .run(
                        Some(&store),
                        self.base,
                        &["rev-list", "--count", &ref_name(key)],
                        &[],
                        GIT_TIMEOUT,
                    )
                    .ok()
                    .and_then(|bytes| String::from_utf8_lossy(&bytes).trim().parse::<u64>().ok())
                    .unwrap_or_default();
                current.push(json!({"hash":key,"workdir":work,"exists":!work.is_empty() && Path::new(work).exists(),
                    "created_at":meta["created_at"],"last_touch":meta["last_touch"],"commits":count}));
            }
        }
        for path in directories(self.base)? {
            if path == store {
                continue;
            }
            if legacy(&path) {
                let size = dir_size(&path)?;
                legacy_size += size;
                archives.push(json!({"name":path.file_name().unwrap().to_string_lossy(),
                    "size_bytes":size,"mtime":modified(&path)}));
            } else if path.join("HEAD").is_file() {
                let work = workdir(&path).ok().flatten();
                let exists = work
                    .as_ref()
                    .is_some_and(|p| !p.is_empty() && Path::new(p).exists());
                old.push(json!({"path":path,"workdir":work,"exists":exists}));
            }
        }
        Ok(
            json!({"base":self.base,"store_size_bytes":dir_size(&store)?,"legacy_size_bytes":legacy_size,
            "total_size_bytes":dir_size(self.base)?,"project_count":current.len(),"projects":current,
            "pre_v2_projects":old,"legacy_archives":archives}),
        )
    }

    pub fn clear_all(&self) -> io::Result<Value> {
        if !self.base.try_exists()? {
            return Ok(json!({"deleted":false,"bytes_freed":0}));
        }
        let _lease = store_lock(self.base)?;
        let bytes = dir_size(self.base)?;
        fs::remove_dir_all(self.base)?;
        Ok(json!({"deleted":true,"bytes_freed":bytes}))
    }
    pub fn clear_legacy(&self) -> io::Result<Value> {
        let (mut deleted, mut errors, mut freed) = (0, 0, 0u64);
        if self.base.try_exists()? {
            let _lease = store_lock(self.base)?;
            for path in directories(self.base)?
                .into_iter()
                .filter(|path| legacy(path))
            {
                let size = dir_size(&path)?;
                if fs::remove_dir_all(path).is_ok() {
                    deleted += 1;
                    freed += size;
                } else {
                    errors += 1;
                }
            }
        }
        Ok(json!({"deleted":deleted,"errors":errors,"bytes_freed":freed}))
    }
}

crate::hermes_cli::config::readers! {
    Cfg {
        auto_prune => false,
        retention_days => 7,
        min_interval_hours => 24,
        max_total_size_mb => 500,
        enabled => false,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Meta {
        created_at,
        hash ["_hash"] || "",
        workdir || "",
        workdir_parent_dev,
        workdir_parent_ino,
    }
}

crate::native::inputs::required! {
    Out {
        legacy_archives,
        projects,
    }
    Repo {
        marker_unreadable,
        path,
        workdir,
    }
    Result {
        bytes_freed,
        deleted_orphan,
        deleted_stale,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cfg {
        auto_prune => false,
        enabled => false,
        max_total_size_mb => 500,
        min_interval_hours => 24,
        retention_days => 7,
    }
    Meta {
        last_touch => 0,
    }
}

crate::native::inputs::assign! {
    Out {
        set_bytes_freed ["bytes_freed"],
        set_deleted ["deleted"] => true,
        set_error ["error"],
        set_pre_v2_projects ["pre_v2_projects"],
        set_project_count ["project_count"],
        set_result ["result"],
        set_skipped ["skipped"] => true,
        set_store_size_bytes ["store_size_bytes"],
        set_total_size_bytes ["total_size_bytes"],
    }
    Result {
        set_bytes_freed ["bytes_freed"],
    }
}

#[cfg(test)]
mod tests {
    use super::super::pruning::tests::{MockGit, Tmp};
    use super::*;
    #[test]
    fn automatic_maintenance_does_not_drop_orphans() {
        let tmp = Tmp::new();
        let base = tmp.0.join("base");
        let shadow = base.join("shadow");
        fs::create_dir_all(&shadow).unwrap();
        fs::write(shadow.join("HEAD"), "ref").unwrap();
        let m = Maintenance::new(&base, &MockGit);
        let config = json!({"checkpoints":{"auto_prune":true,"retention_days":0}});
        assert_eq!(
            m.auto_prune_from_config(&config, 1000.)["result"]["scanned"],
            1
        );
        assert_eq!(m.auto_prune_from_config(&config, 1001.)["skipped"], true);
        assert!(shadow.exists());
        assert_eq!(
            m.prune_checkpoints(&Retention::default(), 1001.)
                .deleted_orphan,
            1
        );
        assert!(!shadow.exists());
    }
    #[test]
    fn missing_or_changed_parent_is_not_a_deletion_signal() {
        let tmp = Tmp::new();
        let path = tmp.0.join("missing");
        fs::write(tmp.0.join("sibling"), b"test").unwrap();
        assert!(!workdir_is_observably_gone(&path, None, true));
        assert!(!workdir_is_observably_gone(&path, Some((0, 0)), true));
        assert!(workdir_is_observably_gone(&path, None, false));
    }
    #[test]
    fn legacy_cleanup_leaves_current_store_intact() {
        let tmp = Tmp::new();
        let base = tmp.0.join("base");
        fs::create_dir_all(base.join("legacy-1")).unwrap();
        fs::write(base.join("legacy-1/a"), b"old").unwrap();
        fs::create_dir_all(base.join("store")).unwrap();
        let m = Maintenance::new(&base, &MockGit);
        assert_eq!(m.store_status().unwrap()["legacy_size_bytes"], 3);
        assert_eq!(m.clear_legacy().unwrap()["deleted"], 1);
        assert!(base.join("store").exists());
        assert_eq!(m.clear_all().unwrap()["deleted"], true);
    }
}
