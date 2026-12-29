use super::{local_env_policy::ACTIVE_VENV_MARKER_VARS, terminal_scope::Variables};
use std::{
    env,
    path::{Path, PathBuf},
};

fn same_path(left: &Path, right: &Path) -> bool {
    if cfg!(windows) {
        left.to_string_lossy()
            .eq_ignore_ascii_case(&right.to_string_lossy())
    } else {
        left == right
    }
}
pub fn build_repo_root_aliases(resolved: &Path, lexical: &Path, home: &Path) -> Vec<PathBuf> {
    let mut candidates = vec![resolved.to_owned(), lexical.to_owned()];
    let mut homes = vec![home];
    if let Some(parent) = home
        .parent()
        .filter(|p| p.ends_with("profiles"))
        .and_then(Path::parent)
    {
        homes.push(parent)
    }
    for h in homes {
        if let Ok(real) = h.canonicalize() {
            if let Ok(rel) = resolved.strip_prefix(real) {
                candidates.push(h.join(rel))
            }
        }
        if let Some(name) = resolved.file_name() {
            let link = h.join(name);
            if let (Ok(a), Ok(b)) = (link.canonicalize(), resolved.canonicalize()) {
                if same_path(&a, &b) {
                    candidates.push(link)
                }
            }
        }
    }
    let mut out: Vec<PathBuf> = vec![];
    for p in candidates {
        if !out.iter().any(|v| same_path(v, &p)) {
            out.push(p)
        }
    }
    out
}
pub fn validated_runtime_venv(env: &Variables, aliases: &[PathBuf]) -> Option<PathBuf> {
    let candidate = PathBuf::from(env.get("VIRTUAL_ENV")?);
    (aliases
        .iter()
        .any(|p| same_path(&candidate, &p.join("venv")))
        && candidate.join("pyvenv.cfg").is_file())
    .then_some(candidate)
}
pub fn strip_owned_pythonpath(env: &mut Variables, aliases: &[PathBuf], site_packages: &[PathBuf]) {
    let Some(raw) = env.get("PYTHONPATH") else {
        return;
    };
    let kept: Vec<_> = env::split_paths(raw)
        .filter(|item| {
            item.as_os_str().is_empty()
                || !aliases
                    .iter()
                    .chain(site_packages)
                    .any(|p| same_path(p, item))
        })
        .collect();
    if kept.is_empty() {
        env.remove("PYTHONPATH");
    } else if let Ok(value) = env::join_paths(kept) {
        env.insert("PYTHONPATH".into(), value.to_string_lossy().into_owned());
    } else {
        env.remove("PYTHONPATH");
    }
}
pub fn strip_owned_pythonpath_and_runtime_markers(
    env: &mut Variables,
    aliases: &[PathBuf],
    site_packages: &[PathBuf],
) {
    strip_owned_pythonpath(env, aliases, site_packages);
    for name in ACTIVE_VENV_MARKER_VARS {
        env.remove(name);
    }
}
