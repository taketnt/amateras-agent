//! Portable home file selection and private local quick snapshots.
use super::{
    archive_safe::{normalize_archive_parts, stage_bytes, stage_path},
    backup_atomic::publish_private_tree,
    backup_sqlite::safe_copy_db,
    home_data_layout as layout,
};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
    time::Duration,
};

pub const QUICK_SNAPSHOTS_DIR: &str = "state-snapshots";
pub const QUICK_DEFAULT_KEEP: usize = 20;
pub const PRE_UPDATE_DEFAULT_KEEP: usize = 5;
pub const PRE_MIGRATION_DEFAULT_KEEP: usize = 5;
pub const QUICK_STATE_FILES: &[&str] = &[
    "state.db",
    "config.yaml",
    "cron/jobs.json",
    "cron/executions.db",
    "gateway_state.json",
    "channel_directory.json",
    "channel_aliases.json",
    "processes.json",
    "projects.db",
    "response_store.db",
    "memory_store.db",
    "verification_evidence.db",
    "kanban.db",
    "kanban/boards",
];

fn nonportable(parts: &[&str]) -> bool {
    let sub = if parts.len() >= 3 && parts[0] == "profiles" {
        &parts[2..]
    } else {
        parts
    };
    let Some(&first) = sub.first() else {
        return true;
    };
    let rel = sub.join("/");
    layout::is_proxy_token_path(parts)
        || layout::HOST_MANAGED_ROOT_DIRS.contains(&first)
        || layout::SECRET_CACHE_STORES.contains(&rel.as_str())
        || layout::CREDENTIAL_STORE_DIRS
            .iter()
            .any(|d| Path::new(&rel).starts_with(*d))
        || sub.starts_with(&layout::PROVIDER_PLUGIN_SNAPSHOT_PARTS)
        || layout::BRIDGE_LOG_PARTS.contains(&sub)
        || matches!(
            first,
            "browser_profiles" | "installs" | "tools" | "local-runtime" | "_external"
        )
        || (parts[0] == "profiles" && parts.get(1).is_some_and(|s| s.starts_with('.')))
        || parts.iter().any(|p| {
            matches!(
                *p,
                ".env"
                    | ".op.env"
                    | "auth.json"
                    | "vault.key"
                    | "vault.json.enc"
                    | "gateway.pid"
                    | "cron.pid"
                    | ".backup.lock"
            ) || p.ends_with(".db-wal")
                || p.ends_with(".db-shm")
                || p.ends_with(".db-journal")
        })
}

pub fn should_exclude(rel: &str) -> bool {
    let lower = rel.to_ascii_lowercase();
    let Ok(p) = normalize_archive_parts(&lower) else {
        return true;
    };
    let name = *p.last().unwrap();
    let sub = if p.len() >= 3 && p[0] == "profiles" {
        &p[2..]
    } else {
        &p[..]
    };
    nonportable(&p)
        || p[0] == "amateras-agent"
        || (sub[0] == "cache"
            && sub.len() > 1
            && !matches!(
                sub[1],
                "images"
                    | "audio"
                    | "videos"
                    | "documents"
                    | "screenshots"
                    | "citations"
                    | "generated"
                    | "spillover"
                    | "pruned"
            ))
        || p.iter().any(|v| {
            matches!(
                *v,
                "__pycache__"
                    | ".git"
                    | "node_modules"
                    | "backups"
                    | "state-snapshots"
                    | "checkpoints"
                    | "browser-profiles"
                    | "browser-profile"
                    | ".venv"
                    | "venv"
                    | "site-packages"
                    | ".cache"
                    | ".tox"
                    | ".nox"
                    | ".pytest_cache"
                    | ".mypy_cache"
                    | ".ruff_cache"
            )
        })
        || name.starts_with("state.db.pre-update-emergency-")
        || name.starts_with("state.db.replaced-")
        || name.starts_with("state.db.retired")
        || name.ends_with(".pyc")
        || name.ends_with(".pyo")
}

pub fn import_skipped(rel: &str) -> bool {
    let lower = rel.to_ascii_lowercase();
    let Ok(parts) = normalize_archive_parts(&lower) else {
        return true;
    };
    should_exclude(rel)
        || matches!(
            *parts.last().unwrap(),
            "gateway_state.json" | "gateway.lock" | "processes.json"
        )
        || (layout::profile_root_entry(&parts) == Some("cache")
            && super::backup_restore::result_home(&parts).is_none())
}

fn id_ok(id: &str) -> bool {
    !id.starts_with('.') && normalize_archive_parts(id).is_ok_and(|parts| parts.as_slice() == [id])
}

pub fn quick_snapshot_dir(home: &Path, id: &str) -> Option<PathBuf> {
    let root = home.canonicalize().ok()?.join(QUICK_SNAPSHOTS_DIR);
    let dir = root.join(id);
    (id_ok(id)
        && dir.is_dir()
        && dir.canonicalize().ok()? == dir
        && dir.join("manifest.json").symlink_metadata().ok()?.is_file())
    .then_some(dir)
}

pub fn list_quick_snapshots(home: &Path) -> io::Result<Vec<Value>> {
    let mut out = vec![];
    let root = home.canonicalize()?.join(QUICK_SNAPSHOTS_DIR);
    if !root.try_exists()? {
        return Ok(out);
    }
    if root.canonicalize()? != root {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    for entry in fs::read_dir(root)? {
        let name = entry?.file_name();
        let Some(id) = name.to_str() else { continue };
        if let Some(dir) = quick_snapshot_dir(home, id) {
            let path = dir.join("manifest.json");
            if path.metadata()?.len() > 8_388_608 {
                continue;
            }
            if let Ok(meta) = serde_json::from_slice::<Value>(&fs::read(path)?) {
                if meta["id"] == id && meta["files"].is_object() {
                    out.push(meta);
                }
            }
        }
    }
    out.sort_by(|a, b| b["id"].as_str().cmp(&a["id"].as_str()));
    Ok(out)
}

/// Caller supplies an empty private staging directory under its exclusive backup lock.
/// Paths are relative to the selected profile. Never remove older recovery points.
pub fn create_quick_snapshot(
    home: &Path,
    staging: &Path,
    id: &str,
    files: &[String],
    max_bytes: Option<u64>,
    approve: impl FnOnce(&Path, &Path, &[String]) -> bool,
) -> io::Result<Value> {
    let root = home.join(QUICK_SNAPSHOTS_DIR);
    let dst = root.join(id);
    if !id_ok(id)
        || home.canonicalize()? != home
        || staging.parent() != Some(root.as_path())
        || staging.canonicalize()? != staging
        || fs::read_dir(staging)?.next().is_some()
        || dst.try_exists()?
        || !approve(home, &dst, files)
    {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let mut manifest = BTreeMap::new();
    let mut oversized = vec![];
    let mut failed = vec![];
    for rel in files {
        let parts = normalize_archive_parts(rel)?;
        let board = parts.len() == 4
            && parts.starts_with(&["kanban", "boards"])
            && parts[3].ends_with(".db");
        if should_exclude(rel)
            || (!QUICK_STATE_FILES.contains(&rel.as_str()) && !board)
            || parts.join("/") != *rel
        {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let src = home.join(rel);
        if !src.try_exists()? {
            continue;
        }
        if !src.symlink_metadata()?.is_file() || src.canonicalize()? != src {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let size = src.metadata()?.len();
        if max_bytes.is_some_and(|limit| size > limit) {
            oversized.push(rel);
            continue;
        }
        let path = if rel.ends_with(".db") {
            let target = stage_path(staging, rel, false)?;
            if !safe_copy_db(&src, &target, Duration::from_secs(30)) {
                failed.push(rel);
                continue;
            }
            target
        } else {
            stage_bytes(staging, rel, &fs::read(&src)?)?
        };
        manifest.insert(rel.clone(), path.metadata()?.len());
    }
    if manifest.is_empty() {
        return Err(io::Error::other("no files captured"));
    }
    let total = manifest
        .values()
        .try_fold(0u64, |a, b| a.checked_add(*b))
        .ok_or(io::ErrorKind::InvalidData)?;
    let meta = json!({"id":id,"timestamp":id.chars().take(15).collect::<String>(),"label":id.get(16..),
        "file_count":manifest.len(),"total_size":total,"files":manifest,"failed_dbs":failed,"oversized_skipped":oversized});
    stage_bytes(staging, "manifest.json", &serde_json::to_vec_pretty(&meta)?)?;
    publish_private_tree(staging, &dst)?;
    Ok(meta)
}

crate::native::failure::named! {
    BackupInProgressError: ["RuntimeError", "Exception"],
}

pub const ORDERED_QUICK_STATE_FILES: &[&str] = &[
    "state.db",
    "config.yaml",
    ".env",
    "auth.json",
    "cron/jobs.json",
    "cron/executions.db",
    "gateway_state.json",
    "channel_directory.json",
    "channel_aliases.json",
    "processes.json",
    "gateway/discord_message_recovery.db",
    "projects.db",
    "response_store.db",
    "memory_store.db",
    "verification_evidence.db",
    "kanban.db",
    "kanban/boards",
    "pairing",
    "platforms/pairing",
    "feishu_comment_pairing.json",
];

crate::native::inputs::fields! {
    @module runtime_inputs;
    Meta {
        files => {},
    }
}

crate::native::inputs::assign! {
    Result {
        set_profile ["profile"],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_exclusions_and_snapshot_ids() {
        assert!(should_exclude("profiles/p/state.db-wal"));
        assert!(should_exclude("profiles/p/auth.json"));
        assert!(!should_exclude("profiles/p/state.db"));
        assert!(import_skipped("cache/images/p.png"));
        assert!(!import_skipped("profiles/p/cache/spillover/a"));
        assert!(!id_ok("../x") && !id_ok("x/y") && id_ok("20260713-092000"));
    }
}
