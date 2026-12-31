//! Runtime markers for the local control process. No terminal target inference.
use std::{collections::HashMap, path::Path, sync::OnceLock};
pub fn is_termux_in(version: &str, prefix: &str) -> bool {
    !version.is_empty() || prefix.contains("com.termux/files/usr")
}
pub fn is_termux() -> bool {
    is_termux_in(
        &std::env::var("TERMUX_VERSION").unwrap_or_default(),
        &std::env::var("PREFIX").unwrap_or_default(),
    )
}
fn read(path: &str) -> String {
    std::fs::read_to_string(path).unwrap_or_default()
}
pub fn is_wsl() -> bool {
    static WSL: OnceLock<bool> = OnceLock::new();
    *WSL.get_or_init(|| {
        read("/proc/version")
            .to_ascii_lowercase()
            .contains("microsoft")
    })
}
pub fn container_markers(cgroup: &str, mounts: &str) -> bool {
    [
        "docker",
        "podman",
        "/lxc/",
        "kubepods",
        "containerd",
        "crio",
    ]
    .iter()
    .any(|p| cgroup.contains(*p))
        || mounts.lines().any(|l| {
            l.split_whitespace().nth(4) == Some("/")
                && ["kubepods", "containerd", "crio"]
                    .iter()
                    .any(|p| l.contains(*p))
        })
}
fn container_files_present() -> bool {
    Path::new("/.dockerenv").exists()
        || Path::new("/run/.containerenv").exists()
        || container_markers(&read("/proc/1/cgroup"), &read("/proc/self/mountinfo"))
}
pub fn is_container_in(env: &HashMap<String, String>) -> bool {
    env.get("KUBERNETES_SERVICE_HOST")
        .is_some_and(|s| !s.is_empty())
        || container_files_present()
}
pub fn is_container() -> bool {
    static CONTAINER: OnceLock<bool> = OnceLock::new();
    *CONTAINER.get_or_init(|| {
        std::env::var_os("KUBERNETES_SERVICE_HOST").is_some_and(|v| !v.is_empty())
            || container_files_present()
    })
}
pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[
        Input::new("PREFIX", InputType::Text, None),
        Input::new("TERMUX_VERSION", InputType::Text, None),
    ]
};

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn root_only() {
        assert!(!container_markers("", "1 2 3 / /var/lib/containerd rw"));
        assert!(container_markers("", "1 2 3 / / rw - overlay kubepods"));
        assert!(container_markers("0::/lxc/abc", ""));
    }
}
