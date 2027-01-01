//! Publication guards shared by profile writers and local runtime installers.
use super::auth_store_paths::store_lock_path;
use std::{
    collections::BTreeSet,
    fs::{self, File},
    io,
    path::{Path, PathBuf},
};

pub fn lease_dirs(generation: &Path) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    if let (Some(parent), Some(name)) = (generation.parent(), generation.file_name()) {
        if let Some(root) = parent.parent() {
            if parent.ends_with("environments") {
                paths.push(root.join("leases/environments").join(name));
            } else if parent.ends_with("pm-runtime/generations") {
                if let Some(base) = root.parent() {
                    paths.push(base.join("leases/pm-runtime").join(name));
                }
            }
        }
    }
    paths.push(generation.join(".leases"));
    paths
}

// Reserve names exclusively. Never steal a reservation after a timeout.
pub struct ConfigWriteLocks(Vec<PathBuf>);

impl Drop for ConfigWriteLocks {
    fn drop(&mut self) {
        for path in self.0.iter().rev() {
            let _ = fs::remove_file(path);
        }
    }
}

fn identities(configs: &[&Path]) -> io::Result<BTreeSet<PathBuf>> {
    let mut paths = BTreeSet::new();
    for config in configs {
        let name = config.file_name().ok_or(io::ErrorKind::InvalidInput)?;
        let parent = config
            .parent()
            .ok_or(io::ErrorKind::InvalidInput)?
            .canonicalize()?;
        let entry = parent.join(name);
        let mut suffix = entry.as_os_str().to_owned();
        suffix.push(".lock");
        for lock in [store_lock_path(&entry, true), PathBuf::from(suffix)] {
            let mut marker = lock.into_os_string();
            marker.push(".write");
            paths.insert(PathBuf::from(marker));
        }
    }
    Ok(paths)
}

pub fn config_write_locks(configs: &[&Path]) -> io::Result<ConfigWriteLocks> {
    let paths = identities(configs)?;
    let mut held = ConfigWriteLocks(Vec::new());
    for path in &paths {
        File::create_new(path)?;
        held.0.push(path.clone());
    }
    if paths != identities(configs)? {
        return Err(io::Error::other("config lock path changed"));
    }
    Ok(held)
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        config_after,
    }
    Row {
        committed,
        kind,
    }
}

pub const INSTALL_LOCK_TIMEOUT_SECONDS: f64 = 10.0;

crate::native::inputs::required! {
    Entry {
        config,
        previous,
    }
    Row {
        configs,
        facts_before,
        metadata_after,
        metadata_before,
        target_existed,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Row {
        configs ["configs"],
    }
}

crate::native::inputs::assign! {
    Row {
        set_committed ["committed"] => true,
    }
}

crate::native::inputs::checks! {
    Row {
        has_committed ["committed"] truthy,
        kind_is_plugin ["kind"] eq => "plugin",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_and_legacy_lease_locations() {
        let p = Path::new("root/pm-runtime/generations/abc");
        assert_eq!(
            lease_dirs(p),
            vec![
                PathBuf::from("root/leases/pm-runtime/abc"),
                p.join(".leases")
            ]
        );
        assert_eq!(
            lease_dirs(Path::new("root/environments/a"))[0],
            Path::new("root/leases/environments/a")
        );
        assert_eq!(lease_dirs(Path::new("other/g")).len(), 1);
    }

    #[test]
    fn failed_batch_releases_only_its_own_locks() {
        let dir = std::env::temp_dir().join(format!("amateras-lock-test-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let a = dir.join("a");
        let b = dir.join("b");
        let guard = config_write_locks(&[&b]).unwrap();
        assert!(config_write_locks(&[&a, &b]).is_err());
        assert!(config_write_locks(&[&a, &a]).is_ok());
        assert!(config_write_locks(&[&b]).is_err());
        drop(guard);
        fs::remove_dir(dir).unwrap();
    }
}
