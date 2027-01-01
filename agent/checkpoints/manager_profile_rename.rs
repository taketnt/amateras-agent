use super::manager::{
    list_projects, normalize_path, project_hash, ref_name, store_has_head, store_path,
};
use serde_json::{Map, Value};
use std::{
    io,
    path::{Path, PathBuf},
};

pub fn rebase_ledger_paths(
    ledger: &Map<String, Value>,
    old: &Path,
    new: &Path,
) -> Map<String, Value> {
    ledger
        .iter()
        .map(|(k, v)| {
            let path = Path::new(k);
            let key = match path.strip_prefix(old) {
                Ok(suffix) if suffix.as_os_str().is_empty() => new.to_string_lossy().into_owned(),
                Ok(suffix) => new.join(suffix).to_string_lossy().into_owned(),
                Err(_) => k.clone(),
            };
            (key, v.clone())
        })
        .collect()
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct MigrationCounts {
    pub scanned: usize,
    pub migrated: usize,
    pub errors: usize,
}

pub struct Rekey {
    pub old_hash: String,
    pub new_hash: String,
    pub old_ref: String,
    pub new_ref: String,
    pub old_workdir: PathBuf,
    pub new_workdir: PathBuf,
    pub metadata: Map<String, Value>,
}

impl Rekey {
    pub fn merged_ledger(
        &self,
        old: &Map<String, Value>,
        existing: Map<String, Value>,
    ) -> Map<String, Value> {
        let mut ledger = rebase_ledger_paths(old, &self.old_workdir, &self.new_workdir);
        ledger.extend(existing);
        ledger
    }
}

fn plan(mut meta: Map<String, Value>, old: &Path, new: &Path) -> io::Result<Option<Rekey>> {
    let Some(raw) = meta
        .get("workdir")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    else {
        return Ok(None);
    };
    let old_workdir = normalize_path(Path::new(raw))?;
    let Ok(relative) = old_workdir.strip_prefix(old) else {
        return Ok(None);
    };
    let new_workdir = normalize_path(&new.join(relative))?;
    if !new_workdir.starts_with(new) || !new_workdir.is_dir() {
        return Ok(None);
    }
    let Some(Value::String(old_hash)) = meta.remove("_hash") else {
        return Err(io::ErrorKind::InvalidData.into());
    };
    if old_hash.len() != 16 || !old_hash.bytes().all(|c| c.is_ascii_hexdigit()) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let new_hash = project_hash(&new_workdir)?;
    if old_hash == new_hash {
        return Ok(None);
    }
    meta.insert(
        "workdir".into(),
        Value::from(new_workdir.to_str().ok_or(io::ErrorKind::InvalidData)?),
    );
    #[cfg(unix)]
    if let Some(parent) = new_workdir.parent() {
        use std::os::unix::fs::MetadataExt;
        if let Ok(info) = parent.metadata() {
            if info.dev() != 0 && info.ino() != 0 {
                meta.insert("workdir_parent_dev".into(), info.dev().into());
                meta.insert("workdir_parent_ino".into(), info.ino().into());
            }
        }
    }
    Ok(Some(Rekey {
        old_ref: ref_name(&old_hash),
        new_ref: ref_name(&new_hash),
        old_hash,
        new_hash,
        old_workdir,
        new_workdir,
        metadata: meta,
    }))
}

/// The caller owns the store lock and commits the metadata, ledger and Git
/// references together. A destination with divergent history must be rejected.
pub fn migrate_profile_checkpoint_projects(
    old: &Path,
    new: &Path,
    mut rekey: impl FnMut(&Path, &Rekey) -> io::Result<()>,
) -> io::Result<MigrationCounts> {
    let old = normalize_path(old)?;
    let new = normalize_path(new)?;
    let store = store_path(&new.join("checkpoints"));
    let mut result = MigrationCounts::default();
    if old == new || !store_has_head(&store) {
        return Ok(result);
    }
    for meta in list_projects(&store)? {
        result.scanned += 1;
        match plan(meta, &old, &new) {
            Ok(None) => continue,
            Ok(Some(change)) => match rekey(&store, &change) {
                Ok(()) => result.migrated += 1,
                Err(_) => result.errors += 1,
            },
            Err(_) => result.errors += 1,
        }
    }
    Ok(result)
}

crate::native::inputs::assign! {
    Result {
        set_errors ["errors"] => 1,
    }
}

crate::native::inputs::checks! {
    Meta {
        has_workdir ["workdir"] truthy,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn sibling_prefix_is_not_rebased() {
        let ledger = json!({"old/path":1,"oldish/path":2,"old":3});
        let updated = rebase_ledger_paths(
            ledger.as_object().unwrap(),
            Path::new("old"),
            Path::new("new"),
        );
        assert_eq!(updated[Path::new("new").join("path").to_str().unwrap()], 1);
        assert_eq!(updated["oldish/path"], 2);
        assert_eq!(updated["new"], 3);
    }

    #[test]
    fn counts_committed_projects_only() {
        let tmp = std::env::temp_dir().join(format!("amateras-rename-{}", std::process::id()));
        let old = tmp.join("old");
        let new = tmp.join("new");
        let store = new.join("checkpoints/store");
        std::fs::create_dir(&tmp).unwrap();
        std::fs::create_dir_all(store.join("projects")).unwrap();
        std::fs::write(store.join("HEAD"), "").unwrap();
        for dir in ["a", "b", "gone"] {
            if dir != "gone" {
                std::fs::create_dir(new.join(dir)).unwrap();
            }
            let key = project_hash(&old.join(dir)).unwrap();
            std::fs::write(
                store.join(format!("projects/{key}.json")),
                json!({"workdir":old.join(dir)}).to_string(),
            )
            .unwrap();
        }
        let result = migrate_profile_checkpoint_projects(&old, &new, |_, project| {
            assert!(!project.metadata.contains_key("_hash"));
            if project.new_workdir.ends_with("b") {
                return Err(io::ErrorKind::AlreadyExists.into());
            }
            Ok(())
        })
        .unwrap();
        assert_eq!(
            result,
            MigrationCounts {
                scanned: 3,
                migrated: 1,
                errors: 1
            }
        );
        std::fs::remove_dir_all(tmp).unwrap();
    }
}
