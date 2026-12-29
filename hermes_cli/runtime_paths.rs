//! Read-only compatibility surface for an updater using an existing local installation.
//! The caller supplies the paths. This module does not install packages or activate a shell.
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub struct RuntimePaths {
    pub activation_environment: BTreeMap<String, String>,
    pub dependency_home_root: PathBuf,
    pub install_state_dir: PathBuf,
    pub runtime_facts_path: PathBuf,
    pub selected_venv: PathBuf,
    pub site_packages: Vec<PathBuf>,
    pub store_root: PathBuf,
}

pub fn activation_environment(paths: &RuntimePaths) -> &BTreeMap<String, String> {
    &paths.activation_environment
}

pub fn dependency_home_root(paths: &RuntimePaths) -> &Path {
    &paths.dependency_home_root
}

pub fn install_state_dir(paths: &RuntimePaths) -> &Path {
    &paths.install_state_dir
}

pub fn runtime_facts_path(paths: &RuntimePaths) -> &Path {
    &paths.runtime_facts_path
}

pub fn selected_venv(paths: &RuntimePaths) -> &Path {
    &paths.selected_venv
}

pub fn site_packages(paths: &RuntimePaths) -> &[PathBuf] {
    &paths.site_packages
}

pub fn store_root(paths: &RuntimePaths) -> &Path {
    &paths.store_root
}
