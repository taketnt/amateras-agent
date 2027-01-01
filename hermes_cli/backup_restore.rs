//! Preflight a private staged backup before an authorized local restore.
use super::{
    archive_safe::{normalize_archive_parts, validate, Kind, Member},
    backup::{import_skipped, quick_snapshot_dir},
    backup_integrity::{verify_offline, DEFAULT_INTEGRITY_CHECK_MAX_BYTES},
    sqlite_safe_read::has_live_connection,
};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fs, io,
    path::{Path, PathBuf},
};

pub fn is_store_file(path: &Path) -> bool {
    let store = |p: &Path| {
        matches!(
            p.file_name().and_then(|v| v.to_str()),
            Some("state.db" | "shared-state.db")
        )
    };
    store(path) || path.canonicalize().is_ok_and(|p| store(&p))
}

pub fn display_text(text: &str) -> String {
    text.replace('\t', "\\t")
        .replace('\n', "\\n")
        .chars()
        .filter(|c| !c.is_control())
        .collect()
}

pub fn result_home<'a, 'b>(parts: &'a [&'b str]) -> Option<&'a [&'b str]> {
    let offset = if parts.first() == Some(&"profiles") {
        2
    } else {
        0
    };
    let tail = parts.get(offset..)?;
    (tail.len() >= 3 && tail[0] == "cache" && matches!(tail[1], "spillover" | "pruned"))
        .then(|| &parts[..offset])
}

pub fn detect_prefix(paths: &[String]) -> &'static str {
    let roots: BTreeSet<_> = paths
        .iter()
        .filter_map(|s| s.split_once('/').map(|p| p.0))
        .collect();
    if roots.len() == 1 {
        if roots.contains(".amateras") {
            return ".amateras/";
        }
        if roots.contains("amateras") {
            return "amateras/";
        }
    }
    ""
}

pub fn validate_backup_zip(entries: &[Member], limit: u64) -> io::Result<Vec<(usize, String)>> {
    let names = validate(entries, limit)?;
    let files: Vec<String> = names
        .iter()
        .zip(entries)
        .filter(|(_, e)| e.kind == Kind::File)
        .map(|(s, _)| s.clone())
        .collect();
    if !files.iter().any(|p| {
        matches!(
            p.rsplit('/').next(),
            Some("config.yaml" | "state.db" | ".env")
        )
    }) {
        return Err(io::Error::other("no backup markers"));
    }
    let prefix = detect_prefix(&files);
    let mut normalized = Vec::new();
    let mut out = Vec::new();
    for (i, (name, e)) in names.iter().zip(entries).enumerate() {
        if e.kind != Kind::File {
            continue;
        }
        let rel = name.strip_prefix(prefix).unwrap_or(name);
        if import_skipped(rel) {
            continue;
        }
        normalized.push(Member {
            name: rel.into(),
            kind: e.kind,
            size: e.size,
        });
        out.push((i, rel.to_owned()));
    }
    validate(&normalized, limit)?;
    if out.is_empty() {
        return Err(io::Error::other("no portable files"));
    }
    Ok(out)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub source: PathBuf,
    pub destination: PathBuf,
    pub digest: [u8; 32],
    pub epoch_floor: Option<u64>,
}

pub trait RestoreHost {
    /// Establish exclusive local ownership, including database sidecars.
    fn exclusive(&self, home: &Path) -> io::Result<Box<dyn std::any::Any>>;
    fn epoch_floor(&self, destination: &Path) -> io::Result<u64>;
    fn approve(&self, home: &Path, entries: &[Entry]) -> bool;
    /// Check each digest and parent again under lock. Stage DB pages offline,
    /// advance every store epoch beyond both copies, then publish atomically.
    fn publish_verified(&self, home: &Path, entries: &[Entry]) -> io::Result<()>;
}

fn denied() -> io::Error {
    io::ErrorKind::PermissionDenied.into()
}

pub fn restore_quick_snapshot(host: &impl RestoreHost, home: &Path, id: &str) -> io::Result<()> {
    if home.canonicalize()? != home {
        return Err(denied());
    }
    let _exclusive = host.exclusive(home)?;
    let dir = quick_snapshot_dir(home, id).ok_or_else(denied)?;
    let manifest = dir.join("manifest.json");
    if manifest.metadata()?.len() > 8_388_608 {
        return Err(denied());
    }
    let meta: Value = serde_json::from_slice(&fs::read(manifest)?)?;
    let files = meta["files"].as_object().ok_or_else(denied)?;
    if meta["id"] != id
        || files.is_empty()
        || meta["file_count"].as_u64() != Some(files.len() as u64)
    {
        return Err(denied());
    }
    let mut entries = Vec::new();
    let mut seen = BTreeSet::new();
    for (name, size) in files {
        let p = normalize_archive_parts(name)?;
        let board = p.len() == 4 && p.starts_with(&["kanban", "boards"]) && p[3].ends_with(".db");
        if p.join("/") != *name
            || !seen.insert(name.to_lowercase())
            || super::backup::should_exclude(name)
            || (!board && !super::backup::QUICK_STATE_FILES.contains(&name.as_str()))
        {
            return Err(denied());
        }
        let src = dir.join(name);
        let dst = home.join(name);
        if src.canonicalize()? != src
            || !src.symlink_metadata()?.is_file()
            || size.as_u64() != Some(src.metadata()?.len())
        {
            return Err(denied());
        }
        for component in dst.ancestors().take_while(|path| *path != home) {
            match component.symlink_metadata() {
                Ok(m)
                    if m.is_symlink()
                        || component.canonicalize()? != component
                        || (component == dst && !m.is_file())
                        || (component != dst && !m.is_dir()) =>
                {
                    return Err(denied())
                }
                Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
                _ => {}
            }
        }
        if name.ends_with(".db")
            && (has_live_connection(&dst)
                || verify_offline(&src, true, DEFAULT_INTEGRITY_CHECK_MAX_BYTES)["valid"] != true)
        {
            return Err(io::Error::other("database busy or invalid"));
        }
        let epoch_floor = if is_store_file(&dst) {
            Some(host.epoch_floor(&dst)?)
        } else {
            None
        };
        let mut sha = Sha256::new();
        io::copy(&mut fs::File::open(&src)?, &mut sha)?;
        entries.push(Entry {
            source: src,
            destination: dst,
            digest: sha.finalize().into(),
            epoch_floor,
        });
    }
    if !host.approve(home, &entries) {
        return Err(denied());
    }
    host.publish_verified(home, &entries)
}

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        jobs => [],
    }
}

crate::native::inputs::required! {
    SnapshotStore {
        systems,
    }
    SourceCheck {
        message,
        valid,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    SnapshotStore {
        providers,
        systems,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zip_root_cannot_hide_a_duplicate() {
        let f = |s: &str| Member {
            name: s.into(),
            kind: Kind::File,
            size: 1,
        };
        assert!(validate_backup_zip(&[f("config.yaml"), f(".amateras/config.yaml")], 32).is_err());
        let result =
            validate_backup_zip(&[f(".amateras/config.yaml"), f(".amateras/auth.json")], 32)
                .unwrap();
        assert_eq!(result, [(0, "config.yaml".to_string())]);
        let parts = ["profiles", "p", "cache", "pruned", "a"];
        assert_eq!(result_home(&parts), Some(&parts[..2]));
    }
}
