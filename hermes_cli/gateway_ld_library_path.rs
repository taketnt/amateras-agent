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

pub fn is_appimage_mount_path(path: &str, tmpdir: Option<&str>) -> bool {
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
            || tmpdir.is_some_and(|dir| dir.starts_with('/') && normalized(dir) == parent))
}

pub fn durable_ld_library_path(
    env: &str,
    tmpdir: Option<&str>,
    installed: impl FnOnce() -> String,
) -> Vec<String> {
    let durable = |raw: &str| {
        raw.split(':')
            .filter(|p| !p.is_empty() && !is_appimage_mount_path(p, tmpdir))
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    let current = durable(env);
    if current.is_empty() {
        durable(&installed())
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
        let paths = durable_ld_library_path(
            "/tmp/../tmp/.mount_app/lib::/custom/.mount_A",
            Some("/custom/"),
            || "/var/tmp/.mount_X/lib:/cuda/lib".into(),
        );
        assert_eq!(paths, ["/cuda/lib"]);
        let keep = durable_ld_library_path("relative:/tmp/nested/.mount_X", None, || panic!());
        assert_eq!(keep, ["relative", "/tmp/nested/.mount_X"]);
    }
}
