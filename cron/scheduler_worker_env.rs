use std::collections::{HashMap, HashSet};
use std::env::{join_paths, split_paths, JoinPathsError};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

pub type WorkerEnv = HashMap<OsString, OsString>;

fn entries(env: &WorkerEnv) -> Vec<PathBuf> {
    env.get(std::ffi::OsStr::new("PYTHONPATH"))
        .map(|p| {
            split_paths(p)
                .filter(|s| !s.as_os_str().is_empty())
                .collect()
        })
        .unwrap_or_default()
}

pub fn pin_amateras_tree_on_pythonpath(
    env: &mut WorkerEnv,
    root: &Path,
    installed: Option<&Path>,
    dependencies: Option<&Path>,
) -> Result<(), JoinPathsError> {
    if installed.is_some_and(|p| {
        p == root
            || p.canonicalize()
                .is_ok_and(|a| root.canonicalize().ok().as_ref() == Some(&a))
    }) {
        return Ok(());
    }
    let mut seen = HashSet::new();
    let paths = std::iter::once(root.to_owned())
        .chain(dependencies.filter(|p| p.is_dir()).map(Path::to_owned))
        .chain(entries(env))
        .filter(|p| seen.insert(p.clone()));
    env.insert("PYTHONPATH".into(), join_paths(paths)?);
    Ok(())
}

pub fn anchor_pythonpath(env: &mut WorkerEnv, cwd: &Path) -> Result<(), JoinPathsError> {
    let paths = entries(env);
    if paths.is_empty() {
        env.remove(std::ffi::OsStr::new("PYTHONPATH"));
    } else {
        env.insert(
            "PYTHONPATH".into(),
            join_paths(paths.iter().map(|p| cwd.join(p)))?,
        );
    }
    Ok(())
}

crate::native::inputs::fields! {
    @module option_inputs;
    WorkerEnv {
        pythonpath ["PYTHONPATH"] => "",
    }
}

crate::native::inputs::edits! {
    WorkerEnv {
        pop_pythonpath remove ["PYTHONPATH"] => "",
    }
}

crate::native::inputs::assign! {
    WorkerEnv {
        set_pythonpath ["PYTHONPATH"],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pin_and_anchor_without_empty_search_entries() {
        let mut env = WorkerEnv::new();
        env.insert("PYTHONPATH".into(), join_paths(["", "rel", "rel"]).unwrap());
        let cwd = std::env::current_dir().unwrap();
        pin_amateras_tree_on_pythonpath(&mut env, &cwd, None, None).unwrap();
        anchor_pythonpath(&mut env, &cwd).unwrap();
        assert_eq!(entries(&env), vec![cwd.clone(), cwd.join("rel")]);
    }
}
