//! Ownership restoration is delegated to a trusted host with descriptor-relative
//! traversal. Never issue shell commands or follow untrusted sandbox links.
use super::{
    docker::{approved, TerminalHost},
    terminal_scope::TerminalScope,
};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
pub fn runs_as_root(info: &Value) -> bool {
    let name = info["Config"]["User"]
        .as_str()
        .unwrap_or("")
        .split(':')
        .next()
        .unwrap_or("");
    name.is_empty() || name == "root" || name.parse::<u32>().is_ok_and(|v| v == 0)
}
pub fn may_set_file_caps(info: &Value) -> bool {
    let h = &info["HostConfig"];
    h["Privileged"] != false
        || match &h["CapAdd"] {
            Value::Null => false,
            Value::Array(a) => a.iter().any(|c| {
                c.as_str().is_none_or(|s| {
                    matches!(
                        s.to_ascii_uppercase().trim_start_matches("CAP_"),
                        "ALL" | "SETFCAP"
                    )
                })
            }),
            _ => true,
        }
}
pub fn regular_file_in_place(path: &Path) -> bool {
    path.is_absolute()
        && path
            .ancestors()
            .all(|p| p.symlink_metadata().is_ok_and(|m| !m.is_symlink()))
        && path.symlink_metadata().is_ok_and(|m| m.is_file())
}
pub fn sandbox_binds(info: &Value, roots: &[PathBuf]) -> Vec<PathBuf> {
    let mut result = vec![];
    for m in info["Mounts"].as_array().into_iter().flatten() {
        if m["Type"] != "bind" || !matches!(m["Destination"].as_str(), Some("/workspace" | "/root"))
        {
            continue;
        }
        let Some(source) = m["Source"].as_str().map(Path::new) else {
            continue;
        };
        if !source.is_absolute()
            || !source.is_dir()
            || !source.canonicalize().is_ok_and(|p| p == source)
        {
            continue;
        }
        let Some(root) = source.parent().and_then(Path::parent) else {
            continue;
        };
        if roots
            .iter()
            .any(|p| p.canonicalize().is_ok_and(|dir| dir == root))
        {
            result.push(source.into())
        }
    }
    result
}
pub fn hand_back_sandbox_files(
    host: &mut impl TerminalHost,
    scope: &TerminalScope,
    info: &Value,
    uid: u32,
    gid: u32,
    remapped: bool,
) -> Result<(), String> {
    if !cfg!(target_os = "linux")
        || remapped
        || uid == 0
        || gid == 0
        || scope.owner().is_some()
        || scope.terminal_env("TERMINAL_ENV", "") != "docker"
        || info["State"]["Running"] != false
        || may_set_file_caps(info)
    {
        return Err("Ownership change refused".into());
    }
    let task = scope
        .bound_terminal_task()
        .filter(|s| !s.is_empty())
        .ok_or("Task required")?;
    let root = scope.home().join("sandboxes/docker");
    let expected = root.join(super::path_utils::sanitize_task_id_for_path(task));
    let dirs = sandbox_binds(info, &[root]);
    if dirs.is_empty()
        || dirs.iter().any(|p| {
            p.parent() != Some(expected.as_path())
                || !matches!(
                    p.file_name().and_then(|s| s.to_str()),
                    Some("workspace" | "root")
                )
        })
    {
        return Err("Unverified ownership target".into());
    }
    let params = json!({"id":info["Id"],"roots":dirs,"uid":uid,"gid":gid,"no_follow":true,"strip_privileges":true,"single_filesystem":true});
    let response = approved(host, scope, "docker.restore_ownership", &params)?;
    if response["restored"] != true {
        return Err("Ownership restoration not confirmed".into());
    }
    Ok(())
}

crate::native::inputs::fields! {
    @module result_inputs;
    Info {
        config ["Config"] || {},
        host_config ["HostConfig"] || {},
        mounts ["Mounts"] || [],
    }
}

pub const CHOWN_TIMEOUT_S: usize = 10;

crate::native::inputs::required! {
    Info {
        image ["Image"],
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Kwargs {
        input ["input"],
    }
    Options {
        rootless ["rootless"],
        userns ["userns"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Host {
        cap_add ["CapAdd"] || [],
        privileged ["Privileged"],
    }
}
