//! Clone only an explicitly approved active provider into a separate profile.
use super::home_data_layout::SKILL_UNMOUNTABLE_SUBPATHS;
use crate::agent::memory_provider::is_core_memory_provider;
use serde_json::Value;
use std::{fs, io, path::Path};

fn valid(name: &str) -> bool {
    !is_core_memory_provider(name)
        && !matches!(name, "" | "." | "..")
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_.-".contains(&c))
}

pub fn active_memory_provider(config: &Value) -> Option<&str> {
    config["memory"]["provider"]
        .as_str()
        .map(str::trim)
        .filter(|n| valid(n))
}

fn check_path(name: &str) -> bool {
    valid(name)
        && !name.starts_with('.')
        && ![
            "auth",
            "profiles",
            "platforms",
            "runtime",
            "gateway_state",
            "config",
            "proxy_token",
        ]
        .iter()
        .any(|p| name.eq_ignore_ascii_case(p))
        && !SKILL_UNMOUNTABLE_SUBPATHS
            .iter()
            .any(|p| name.eq_ignore_ascii_case(p))
}

pub fn cloned_memory_provider<'a>(home: &Path, config: &'a Value) -> Option<&'a str> {
    let name = active_memory_provider(config)?;
    let dir = home.join(name);
    let file = home.join(format!("{name}.json"));
    (check_path(name)
        && ((!dir.is_symlink() && dir.is_dir()) || (!file.is_symlink() && file.is_file())))
    .then_some(name)
}

fn copy_private(src: &Path, dst: &Path) -> io::Result<()> {
    let meta = src.symlink_metadata()?;
    if meta.is_symlink() || dst.symlink_metadata().is_ok() {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    if meta.is_dir() {
        let mut options = fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut options, 0o700);
        options.create(dst)?;
        for item in fs::read_dir(src)? {
            let item = item?;
            copy_private(&item.path(), &dst.join(item.file_name()))?;
        }
    } else if meta.is_file() {
        #[cfg(unix)]
        if std::os::unix::fs::MetadataExt::nlink(&meta) != 1 {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let mut input = fs::File::open(src)?;
        let mut output = options.open(dst)?;
        io::copy(&mut input, &mut output)?;
        output.sync_all()?;
    } else {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    Ok(())
}

/// Caller holds both profile locks and owns the fresh destination staging directory.
pub fn clone_memory_provider_config(
    source: &Path,
    profile: &Path,
    config: &Value,
    approve: impl FnOnce(&Path, &Path, &str) -> bool,
) -> io::Result<bool> {
    let Some(name) = active_memory_provider(config) else {
        return Ok(false);
    };
    let src = source.canonicalize()?;
    let dst = profile.canonicalize()?;
    if !check_path(name)
        || src == dst
        || source.is_symlink()
        || profile.is_symlink()
        || src.starts_with(&dst)
        || dst.starts_with(src.join(name))
        || !approve(&src, &dst, name)
    {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let mut copied = false;
    for (leaf, directory) in [(name.to_owned(), true), (format!("{name}.json"), false)] {
        let path = src.join(&leaf);
        match path.symlink_metadata() {
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
            Ok(meta) if meta.is_symlink() => return Err(io::ErrorKind::PermissionDenied.into()),
            Ok(meta) if meta.is_dir() != directory => continue,
            _ => {}
        }
        copy_private(&path, &dst.join(leaf))?;
        copied = true;
    }
    Ok(copied)
}

/// Invoke an already isolated local hook without loading plugins or credentials.
pub fn notify_memory_provider(
    home: &Path,
    local: &Value,
    managed: &Value,
    effective: impl FnOnce(&Path) -> Option<Value>,
    approved_call: impl FnOnce(&Path, &str) -> Result<(), String>,
) -> bool {
    if active_memory_provider(local).is_none() && active_memory_provider(managed).is_none() {
        return false;
    }
    let Some(cfg) = effective(home) else {
        return false;
    };
    active_memory_provider(&cfg)
        .is_some_and(|name| check_path(name) && approved_call(home, name).is_ok())
}

crate::hermes_cli::config::readers! {
    Config {
        memory_provider ["memory", "provider"],
    }
}

crate::native::patterns::compiled!(PROVIDER_NAME_PATTERN, r#"^[A-Za-z0-9_.-]+$"#);

crate::native::inputs::fields! {
    @module option_inputs;
    Memory {
        provider,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn paths_and_builtins_cannot_trigger_a_clone() {
        for name in ["..", ".", "../x", "default", "none", "x/y", ""] {
            assert!(active_memory_provider(&json!({"memory":{"provider":name}})).is_none());
        }
        assert!(!check_path("auth"));
        assert!(!notify_memory_provider(
            Path::new("."),
            &Value::Null,
            &Value::Null,
            |_| panic!(),
            |_, _| panic!()
        ));
    }

    #[test]
    fn approved_copy_is_exclusive() {
        let root = std::env::temp_dir().join(format!("amateras-memory-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let dst = root.join("new");
        fs::create_dir(&dst).unwrap();
        fs::write(root.join("example.json"), b"{}").unwrap();
        let cfg = json!({"memory":{"provider":"example"}});
        assert!(clone_memory_provider_config(&root, &dst, &cfg, |_, _, _| false).is_err());
        assert!(clone_memory_provider_config(&root, &dst, &cfg, |_, _, _| true).unwrap());
        assert_eq!(cloned_memory_provider(&dst, &cfg), Some("example"));
        assert!(clone_memory_provider_config(&root, &dst, &cfg, |_, _, _| true).is_err());
        fs::remove_dir_all(root).unwrap();
    }
}
