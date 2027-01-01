use std::path::{Component, Path, PathBuf};
pub fn is_credential_name(name: &str) -> bool {
    let folded = name.to_ascii_lowercase();
    [".env", "id_rsa", "id_dsa", "id_ecdsa", "id_ed25519"]
        .iter()
        .any(|v| folded.starts_with(v))
        || [".pem", ".key", ".p12", ".pfx", "_history"]
            .iter()
            .any(|v| folded.ends_with(v))
        || matches!(
            folded.as_str(),
            ".netrc" | "_netrc" | ".pgpass" | ".npmrc" | ".pypirc" | ".git-credentials"
        )
}
pub fn is_nt_namespace_path(path: &str) -> bool {
    let path = path.replace('/', "\\");
    path.starts_with("\\\\?\\") || path.starts_with("\\\\.\\") || path.starts_with("\\??\\")
}
pub fn pseudo_filesystem(path: &Path) -> bool {
    ["/proc", "/sys", "/dev"]
        .iter()
        .any(|p| path.starts_with(p))
}
pub fn resolve_below(root: &Path, relative: &Path) -> Option<PathBuf> {
    if !root.is_absolute()
        || relative.as_os_str().is_empty()
        || !relative
            .components()
            .all(|c| matches!(c, Component::Normal(_) | Component::CurDir))
    {
        return None;
    }
    let root = root.canonicalize().ok()?;
    let path = root.join(relative).canonicalize().ok()?;
    (path != root && path.starts_with(root)).then_some(path)
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new(
        "AMATERAS_WRITE_SAFE_ROOT",
        InputType::Text,
        None,
    )]
};

pub fn suffix_blocked_proc_suffixes(value: &str) -> bool {
    [
        "/fd/0",
        "/fd/1",
        "/fd/2",
        "/environ",
        "/cmdline",
        "/maps",
        "/smaps",
        "/smaps_rollup",
        "/numa_maps",
        "/mem",
        "/auxv",
        "/pagemap",
    ]
    .iter()
    .any(|part| value.ends_with(part))
}

pub fn matches_blocked_device_paths(value: &str) -> bool {
    matches!(
        value,
        "/dev/zero"
            | "/dev/random"
            | "/dev/urandom"
            | "/dev/full"
            | "/dev/stdin"
            | "/dev/tty"
            | "/dev/console"
            | "/dev/stdout"
            | "/dev/stderr"
            | "/dev/fd/0"
            | "/dev/fd/1"
            | "/dev/fd/2"
    )
}

pub fn matches_blocked_project_env_basenames(value: &str) -> bool {
    matches!(
        value,
        ".env"
            | ".env.local"
            | ".env.development"
            | ".env.production"
            | ".env.test"
            | ".env.staging"
            | ".envrc"
    )
}

pub fn matches_loopback_share_hosts(value: &str) -> bool {
    matches!(value, "localhost" | "[::1]" | "0--1.ipv6-literal.net")
}

pub const ORDERED_SHELL_RC_FILES: &[&str] = &[
    ".bashrc",
    ".zshrc",
    ".profile",
    ".bash_profile",
    ".zprofile",
];

pub const ORDERED_HOME_CREDENTIAL_DIRS: &[&str] = &[
    ".ssh",
    ".aws",
    ".gnupg",
    ".kube",
    ".docker",
    ".azure",
    ".codex",
    ".config/gh",
    ".config/gcloud",
];

crate::native::inputs::required! {
    Info {
        inner_path,
    }
    Share {
        drive,
        host,
        rest,
    }
}
