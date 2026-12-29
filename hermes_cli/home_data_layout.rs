//! Exclusions for portable home data. Legacy entries are deny-list entries only.
use super::auth_store_paths::same_dir;
use std::{
    collections::BTreeSet,
    fs, io,
    path::{Component, Path, PathBuf},
};

pub const PM_RUNTIME_ROOT_DIRS: &[&str] = &["installs", "tools", "cache"];
pub const HOST_MANAGED_ROOT_DIRS: &[&str] = &["portal-recovery", "lost+found"];
pub const PROVIDER_PLUGIN_SNAPSHOT_PARTS: [&str; 2] = ["runtime", "provider-plugins"];
pub const SECRET_CACHE_FILES: &[&str] = &[
    "bws_cache.json",
    "bws_cache.enc.json",
    "op_cache.json",
    "photon-sidecar.json",
];
pub const LEGACY_SECRET_CACHE_PATHS: &[&str] = &[
    "cache/bws_cache.json",
    "cache/bws_cache.enc.json",
    "cache/op_cache.json",
    "runtime/photon-sidecar.json",
];
pub const SECRET_CACHE_STORES: &[&str] = &[
    "bws_cache.json",
    "bws_cache.enc.json",
    "op_cache.json",
    "photon-sidecar.json",
    "cache/bws_cache.json",
    "cache/bws_cache.enc.json",
    "cache/op_cache.json",
    "runtime/photon-sidecar.json",
];
pub const PROXY_TOKEN_FILE: &str = "proxy_token";
pub const HOME_ENV_FILES: &[&str] = &[".env", ".op.env"];
pub const CREDENTIAL_STORE_DIRS: &[&str] = &[
    "mcp-tokens",
    "vault",
    "pairing",
    "platforms/pairing",
    "whatsapp/session",
    "platforms/whatsapp/session",
    "matrix/store",
    "platforms/matrix/store",
    "backend_migration",
];
pub const AMATERAS_PROTECTED_SUBPATHS: &[&str] = &[
    "state.db",
    "sessions",
    "browser-profile",
    "webapp",
    "mcp-tokens",
    "vault",
    "pairing",
    "platforms/pairing",
    "whatsapp/session",
    "platforms/whatsapp/session",
    "matrix/store",
    "platforms/matrix/store",
    "backend_migration",
];
pub const SKILL_UNMOUNTABLE_SUBPATHS: &[&str] = &[
    "state.db",
    "sessions",
    "browser-profile",
    "webapp",
    "mcp-tokens",
    "vault",
    "pairing",
    "platforms/pairing",
    "whatsapp/session",
    "platforms/whatsapp/session",
    "matrix/store",
    "platforms/matrix/store",
    "backend_migration",
    "config.yaml",
    "SOUL.md",
    "memories",
    "logs",
    "skills",
    "cron",
];
pub const BRIDGE_LOG_PARTS: &[&[&str]] = &[
    &["whatsapp", "bridge.log"],
    &["whatsapp", "bridge.log.1"],
    &["platforms", "whatsapp", "bridge.log"],
    &["platforms", "whatsapp", "bridge.log.1"],
];

pub fn provider_plugin_snapshot_dir(
    directory: &Path,
    names: &[&str],
    home: &Path,
) -> BTreeSet<&'static str> {
    let [parent, leaf] = PROVIDER_PLUGIN_SNAPSHOT_PARTS;
    let mut skipped = BTreeSet::new();
    if names.contains(&leaf) {
        if let (Ok(dir), Ok(root)) = (resolve(directory), resolve(home)) {
            if dir == root.join(parent) {
                skipped.insert(leaf);
            }
        }
    }
    skipped
}

pub fn profile_root_entry<'a>(parts: &[&'a str]) -> Option<&'a str> {
    if parts.len() >= 3 && parts[0] == "profiles" {
        Some(parts[2])
    } else {
        parts.first().copied()
    }
}

pub fn is_proxy_token_path(parts: &[&str]) -> bool {
    let idx = if parts.len() >= 3 && parts[0].eq_ignore_ascii_case("profiles") {
        2
    } else {
        0
    };
    let name = parts
        .get(idx)
        .copied()
        .unwrap_or_default()
        .to_ascii_lowercase();
    name == PROXY_TOKEN_FILE || (name.starts_with(".proxy_token.") && name.ends_with(".tmp"))
}

fn resolve(path: &Path) -> io::Result<PathBuf> {
    let mut out = std::env::current_dir()?;
    for c in path.components() {
        match c {
            Component::CurDir => continue,
            Component::ParentDir => {
                out.pop();
            }
            Component::Normal(s) => {
                out.push(s);
                match fs::symlink_metadata(&out) {
                    Ok(meta) if meta.is_symlink() => out = out.canonicalize()?,
                    Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
                    _ => {}
                }
            }
            _ => out.push(c.as_os_str()),
        }
    }
    Ok(out)
}

pub fn is_proxy_token_under(target: &Path, root: &Path) -> io::Result<bool> {
    let name = target.file_name().ok_or(io::ErrorKind::InvalidInput)?;
    let dest = resolve(target.parent().ok_or(io::ErrorKind::InvalidInput)?)?.join(name);
    let home = resolve(root)?;
    for ancestor in dest.ancestors().skip(1) {
        if ancestor == home || same_dir(ancestor, &home) {
            let relative = dest.strip_prefix(ancestor).map_err(io::Error::other)?;
            let parts = relative
                .iter()
                .map(|s| s.to_str().unwrap_or_default())
                .collect::<Vec<_>>();
            return Ok(is_proxy_token_path(&parts));
        }
    }
    Ok(false)
}

pub fn external_lands_on_proxy_token(target: &Path, home: &Path) -> io::Result<bool> {
    if is_proxy_token_under(target, home)? {
        return Ok(true);
    }
    let home = resolve(home)?;
    if let Some(root) = home
        .parent()
        .filter(|p| p.ends_with("profiles"))
        .and_then(Path::parent)
    {
        return is_proxy_token_under(target, root);
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cross_profile_token_and_staging_files_are_protected() {
        assert!(is_proxy_token_path(&[
            "Profiles",
            "p",
            ".Proxy_Token.1.TMP"
        ]));
        assert!(!is_proxy_token_path(&["downloads", "proxy_token"]));
        let root = std::env::temp_dir().join("amateras-layout-test");
        let home = root.join("profiles/a");
        assert!(
            external_lands_on_proxy_token(&root.join("profiles/b/proxy_token"), &home).unwrap()
        );
        assert!(external_lands_on_proxy_token(&root.join("proxy_token"), &home).unwrap());
        assert!(!external_lands_on_proxy_token(&root.join("cache/proxy_token"), &home).unwrap());
    }
}
