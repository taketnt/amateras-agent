//! Filter transient AppImage mounts from service unit library paths.
fn normalized(path: &str) -> String {
    let mut parts = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            _ => parts.push(part),
        }
    }
    let prefix = if path.starts_with("//") && !path.starts_with("///") {
        "//"
    } else {
        "/"
    };
    format!("{prefix}{}", parts.join("/"))
}

pub fn is_appimage_mount_path(path: &str) -> bool {
    if !path.starts_with('/') {
        return false;
    }
    let path = normalized(path);
    let Some((parent, rest)) = path.split_once("/.mount_") else {
        return false;
    };
    !rest.is_empty()
        && !parent.is_empty()
        && (matches!(parent, "/tmp" | "/var/tmp")
            || std::env::var("TMPDIR")
                .is_ok_and(|dir| dir.starts_with('/') && normalized(&dir) == parent))
}

fn durable_components(raw: &str) -> Vec<String> {
    raw.split(':')
        .filter(|p| !p.is_empty() && !is_appimage_mount_path(p))
        .map(str::to_owned)
        .collect()
}

pub fn durable_ld_library_path(
    env_value: &str,
    installed_value: impl FnOnce() -> String,
) -> Vec<String> {
    let current = durable_components(env_value);
    if current.is_empty() {
        durable_components(&installed_value())
    } else {
        current
    }
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new("TMPDIR", InputType::Text, None)]
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transient_only_env_falls_back_to_installed() {
        let paths = durable_ld_library_path("/tmp/../tmp/.mount_app/lib::/tmp/.mount_A", || {
            "/var/tmp/.mount_X/lib:/cuda/lib".into()
        });
        assert_eq!(paths, ["/cuda/lib"]);
        let keep = durable_ld_library_path("relative:/tmp/nested/.mount_X", || panic!());
        // TMPDIR is read from the process environment, as upstream does.
        if let Some(dir) = std::env::var("TMPDIR").ok().filter(|d| d.starts_with('/')) {
            assert!(is_appimage_mount_path(&format!("{dir}/.mount_Y/lib")));
        }
        assert!(!is_appimage_mount_path("/home/.mount_Y"));
        assert_eq!(keep, ["relative", "/tmp/nested/.mount_X"]);
    }
}
