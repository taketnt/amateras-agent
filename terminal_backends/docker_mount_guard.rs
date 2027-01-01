//! Reject broad host mounts and verify an inspected container's bind set.
use serde_json::Value;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MountEntry {
    pub kind: String,
    pub destination: String,
    pub source: String,
    pub writable: bool,
}
pub fn parse_mounts(raw: &str) -> Option<Vec<MountEntry>> {
    let entries: Value = serde_json::from_str(raw).ok()?;
    entries
        .as_array()?
        .iter()
        .map(|v| {
            let kind = v["Type"].as_str().filter(|s| !s.is_empty())?;
            let destination = v["Destination"]
                .as_str()
                .filter(|s| s.starts_with('/'))?
                .trim_end_matches('/');
            Some(MountEntry {
                kind: kind.into(),
                destination: destination.into(),
                source: v["Source"].as_str().unwrap_or("").into(),
                writable: v["RW"] != false,
            })
        })
        .collect()
}
fn is_work_tree(rel: &Path) -> bool {
    let parts: Vec<_> = rel.iter().filter_map(|s| s.to_str()).collect();
    let rest = match parts.as_slice() {
        ["profiles", _, rest @ ..] => rest,
        other => other,
    };
    matches!(
        rest,
        ["workspace", ..]
            | ["kanban", "workspaces", _, ..]
            | ["kanban", "boards", _, "workspaces", _, ..]
            | ["sandboxes", "docker", _, "workspace", ..]
    )
}
pub fn is_within_host_dir(path: &Path, root: &Path) -> bool {
    path.is_absolute()
        && root.is_absolute()
        && path
            .canonicalize()
            .ok()
            .zip(root.canonicalize().ok())
            .is_some_and(|(p, r)| p.starts_with(r))
}
pub fn host_cwd_mount_refusal(
    source: &Path,
    homes: &[PathBuf],
    users: &[PathBuf],
) -> Option<&'static str> {
    if !source.is_absolute() || !source.is_dir() || homes.is_empty() || users.is_empty() {
        return Some("Missing mount or profile context");
    }
    let Ok(real) = source.canonicalize() else {
        return Some("Unresolved mount");
    };
    let mut roots = Vec::new();
    for home in homes {
        let Ok(root) = home.canonicalize() else {
            return Some("Unresolved profile home");
        };
        let profiles = root.join("profiles");
        if profiles.exists() {
            let Ok(entries) = profiles.read_dir() else {
                return Some("Cannot inspect profiles");
            };
            for (i, entry) in entries.enumerate() {
                if i >= 1000 {
                    return Some("Unverified profiles");
                }
                let Ok(entry) = entry else {
                    return Some("Unreadable profile");
                };
                let Ok(path) = entry.path().canonicalize() else {
                    return Some("Unresolved linked profile");
                };
                if path.is_dir() {
                    roots.push(path)
                }
            }
        }
        roots.push(root)
    }
    for user in users {
        let Ok(user) = user.canonicalize() else {
            return Some("Unresolved account home");
        };
        if user.starts_with(&real) {
            return Some("Account home exposed");
        }
    }
    for path in [source, real.as_path()] {
        if path.iter().any(|s| {
            matches!(
                s.to_str(),
                Some(".ssh" | ".aws" | ".gnupg" | ".kube" | ".docker" | ".config")
            )
        }) {
            return Some("Protected directory");
        }
        for home in &roots {
            if home.starts_with(path) {
                return Some("Amateras home exposed");
            }
            if let Ok(rel) = path.strip_prefix(home) {
                if !is_work_tree(rel) {
                    return Some("Not an Amateras work tree");
                }
            }
        }
    }
    None
}
fn source_matches(source: &str, expected: &str) -> bool {
    if source.starts_with("/mnt/wsl/docker-desktop-bind-mounts/")
        || source.starts_with("/run/desktop/mnt/host/wsl/")
    {
        return false;
    }
    let wanted = Path::new(expected);
    let Ok(real) = wanted.canonicalize() else {
        return false;
    };
    let mut paths = vec![PathBuf::from(source)];
    for prefix in ["/run/desktop/mnt/host/", "/host_mnt/"] {
        if let Some(rest) = source.strip_prefix(prefix) {
            paths.push(PathBuf::from(format!("/{rest}")));
            if let Some((letter, tail)) = rest.split_once('/') {
                if letter.len() == 1 && letter.as_bytes()[0].is_ascii_alphabetic() {
                    paths.push(PathBuf::from(format!(
                        "{}:/{tail}",
                        letter.to_ascii_uppercase()
                    )))
                }
            }
        }
    }
    paths
        .into_iter()
        .any(|p| p.is_absolute() && p.canonicalize().is_ok_and(|s| s == real))
}
pub fn cwd_bind_refusal(raw: &str, requested: &[MountEntry]) -> Option<&'static str> {
    let Some(actual) = parse_mounts(raw) else {
        return Some("Unreadable container mounts");
    };
    if actual.len() != requested.len() {
        return Some("Mount count changed");
    }
    let mut remaining = requested.to_vec();
    for mount in actual {
        let Some(i) = remaining.iter().position(|r| {
            r.kind == "bind"
                && mount.kind == r.kind
                && mount.destination == r.destination
                && (!mount.writable || r.writable)
                && source_matches(&mount.source, &r.source)
        }) else {
            return Some("Unapproved host mount");
        };
        remaining.remove(i);
    }
    None
}

crate::native::inputs::fields! {
    @module result_inputs;
    Item {
        destination ["Destination"],
        rw ["RW"],
        source ["Source"] || "",
        type_field ["Type"],
    }
}

pub const MAX_PROFILES: usize = 1000;

crate::native::inputs::checks! {
    Item {
        rw_is_not_false ["RW"] ne => false,
    }
}
