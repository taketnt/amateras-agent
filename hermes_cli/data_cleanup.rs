//! Explicit, profile-scoped removal planning. No automatic removal or service control.
use super::{
    data_cleanup_holders::{lock_paths, quiescent_home, Holders},
    home_data_layout::PROVIDER_PLUGIN_SNAPSHOT_PARTS,
    sqlite_safe_read::connect_tracked,
};
use rusqlite::OpenFlags;
use std::{
    collections::BTreeSet,
    fs, io,
    path::{Path, PathBuf},
    time::Duration,
};

pub const DATA_REMOVED_RECORD: &str = ".amateras-data-removed";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DataRemovalPlan {
    pub home: PathBuf,
    pub remove: Vec<PathBuf>,
    pub keep: Vec<PathBuf>,
    revision: String,
}

pub trait CleanupHost: Holders {
    /// Validate the YAML using the local configuration schema without applying it.
    fn config_marker(&self, path: &Path) -> io::Result<bool>;
    fn auth_store_marker(&self, path: &Path) -> io::Result<bool>;
    /// Include the installation store, bundle, virtual environment and protected mounts.
    fn protected(&self, project: &Path) -> io::Result<Vec<PathBuf>>;
    /// A stable token covering directory identities and all candidate contents, without following links.
    fn revision(&self, home: &Path, paths: &[PathBuf]) -> io::Result<String>;
    fn approve(&self, plan: &DataRemovalPlan) -> bool;
    /// Atomically revalidate the approved token under the lease, then remove only the listed
    /// entries without following links. Record successful cleanup via a private new file.
    fn remove_verified(
        &self,
        lease: &Self::Lease,
        plan: &DataRemovalPlan,
    ) -> io::Result<Vec<PathBuf>>;
}

fn denied() -> io::Error {
    io::ErrorKind::PermissionDenied.into()
}

pub fn is_amateras_state_db(path: &Path) -> bool {
    let check = || -> rusqlite::Result<bool> {
        let db = connect_tracked(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        db.busy_timeout(Duration::from_secs(1))?;
        db.query_row(
            "SELECT count(*) FROM sqlite_master WHERE type='table'
            AND name IN ('schema_version','sessions','messages')",
            [],
            |r| Ok(r.get::<_, i64>(0)? == 3),
        )
    };
    check().unwrap_or(false)
}

pub fn guard_data_removal_home(
    host: &impl CleanupHost,
    home: &Path,
    project: &Path,
    user: &Path,
) -> io::Result<PathBuf> {
    if !home.is_absolute()
        || !home.is_dir()
        || home.canonicalize()? != home
        || home.parent().is_none()
        || user.canonicalize()?.starts_with(home)
        || home.starts_with(project.canonicalize()?)
    {
        return Err(denied());
    }
    for name in ["config.yaml", "state.db", "auth.json", DATA_REMOVED_RECORD] {
        let file = home.join(name);
        if !file.try_exists()?
            || !file.symlink_metadata()?.is_file()
            || file.canonicalize()? != file
        {
            continue;
        }
        let valid = match name {
            "config.yaml" => host.config_marker(&file)?,
            "state.db" => is_amateras_state_db(&file),
            "auth.json" => host.auth_store_marker(&file)?,
            _ => true,
        };
        if valid {
            return Ok(home.to_owned());
        }
    }
    Err(denied())
}

fn visit(path: &Path, protected: &BTreeSet<PathBuf>, plan: &mut DataRemovalPlan) -> io::Result<()> {
    if protected.iter().any(|p| path.starts_with(p)) {
        plan.keep.push(path.into());
        return Ok(());
    }
    let meta = fs::symlink_metadata(path)?;
    if meta.is_symlink() || path.canonicalize()? != path {
        plan.keep.push(path.into());
    } else if protected.iter().any(|p| p.starts_with(path)) {
        if meta.is_dir() {
            for child in fs::read_dir(path)? {
                visit(&child?.path(), protected, plan)?;
            }
        } else {
            plan.keep.push(path.into());
        }
    } else if meta.is_file() || meta.is_dir() {
        plan.remove.push(path.into());
    } else {
        plan.keep.push(path.into());
    }
    Ok(())
}

pub struct Roots<'a> {
    pub home: &'a Path,
    pub project: &'a Path,
    pub user: &'a Path,
    pub machine: &'a Path,
}

pub fn plan_data_removal(host: &impl CleanupHost, r: &Roots<'_>) -> io::Result<DataRemovalPlan> {
    let home = guard_data_removal_home(host, r.home, r.project, r.user)?;
    let machine = r.machine.canonicalize()?;
    if machine != r.machine
        || (home != machine && home.parent() != Some(machine.join("profiles").as_path()))
    {
        return Err(denied());
    }
    let mut protected: BTreeSet<_> = lock_paths(&home)?.into_iter().collect();
    protected.insert(r.project.canonicalize()?);
    protected.insert(home.join(DATA_REMOVED_RECORD));
    protected.insert(home.join("amateras-agent"));
    protected.extend(host.protected(r.project)?);
    if protected.iter().any(|p| !p.is_absolute()) {
        return Err(denied());
    }
    for name in [
        "tools",
        "bin",
        "cache",
        "installs",
        "spawn-ledger.json",
        "spawn-ledger.json.lock",
    ] {
        protected.insert(machine.join(name));
    }
    protected.insert(
        machine
            .join(PROVIDER_PLUGIN_SNAPSHOT_PARTS[0])
            .join(PROVIDER_PLUGIN_SNAPSHOT_PARTS[1]),
    );
    if home == machine {
        protected.insert(machine.join("profiles"));
    }
    let mut plan = DataRemovalPlan {
        home: home.clone(),
        remove: vec![],
        keep: vec![],
        revision: String::new(),
    };
    for child in fs::read_dir(&home)? {
        visit(&child?.path(), &protected, &mut plan)?;
    }
    plan.remove.sort();
    plan.keep.sort();
    plan.revision = host.revision(&home, &plan.remove)?;
    if plan.revision.is_empty() {
        return Err(denied());
    }
    Ok(plan)
}

pub fn remove_data(
    host: &impl CleanupHost,
    r: &Roots<'_>,
    plan: &DataRemovalPlan,
) -> io::Result<Vec<PathBuf>> {
    if plan.home != r.home || !host.approve(plan) {
        return Err(denied());
    }
    let lease = quiescent_home(host, r.home, r.machine)?;
    if &plan_data_removal(host, r)? != plan {
        return Err(io::Error::other("cleanup targets changed"));
    }
    host.remove_verified(&lease, plan)
}

crate::native::inputs::selectors! {
    @module membership;
    Doc {
        config_version ["_config_version"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Doc {
        providers,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protected_ancestor_never_becomes_candidate() {
        let path = PathBuf::from("profile/runtime/active_sessions.lock");
        let mut plan = DataRemovalPlan {
            home: "profile".into(),
            remove: vec![],
            keep: vec![],
            revision: "r".into(),
        };
        visit(
            &path,
            &BTreeSet::from([PathBuf::from("profile/runtime")]),
            &mut plan,
        )
        .unwrap();
        assert!(plan.remove.is_empty());
        assert_eq!(plan.keep, [path]);
    }
}
