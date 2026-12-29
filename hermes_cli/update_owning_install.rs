//! Identify a checkout mistakenly running through another installation.
use std::path::{Path, PathBuf};

fn installation(root: &Path) -> bool {
    root.join("hermes_cli/main.rs").is_file()
        || (root.join("cli.rs").is_file() && root.join("Cargo.toml").is_file())
}

pub fn owning_install_root(
    project: &Path,
    prefix: &Path,
    base: &Path,
    selected: &[PathBuf],
    install_key: impl Fn(&Path) -> Option<String>,
) -> Option<PathBuf> {
    if prefix == base {
        return None;
    }
    let env = prefix.canonicalize().ok()?;
    let root = project.canonicalize().ok()?;
    if !matches!(env.file_name()?.to_str()?, "venv" | ".venv") {
        return None;
    }
    let parent = env.parent()?;
    let owner = if installation(parent) {
        parent.to_path_buf()
    } else {
        let environments = parent.parent()?;
        if environments.file_name()? != "environments" {
            return None;
        }
        let state = environments.parent()?;
        let text = std::fs::read_to_string(state.join("inputs/.project-root")).ok()?;
        let path = Path::new(text.trim_start_matches('\u{feff}').trim());
        if !path.is_absolute()
            || install_key(path)? != state.file_name()?.to_str()?
            || !installation(path)
        {
            return None;
        }
        path.canonicalize().ok()?
    };
    if owner == root
        || selected
            .iter()
            .any(|p| p.canonicalize().ok().as_ref() == Some(&root))
    {
        return None;
    }
    Some(owner)
}

/// Execution is intentionally supplied by the installation owner.
pub fn retarget_to_owning_install(
    owner: Option<&Path>,
    args: &[String],
    run: impl FnOnce(&Path, &[String]) -> std::io::Result<i32>,
) -> std::io::Result<Option<i32>> {
    owner.map(|root| run(root, args)).transpose()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_prefix_never_retargets() {
        let root = Path::new(".");
        let owner = owning_install_root(root, root, root, &[], |_| panic!());
        let result = retarget_to_owning_install(owner.as_deref(), &[], |_, _| panic!());
        assert_eq!(result.unwrap(), None);
    }
}
