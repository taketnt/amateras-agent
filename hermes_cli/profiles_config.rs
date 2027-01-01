//! Best-effort migration of a private, newly staged profile copy.
use super::config_strict_read::{require_readable_strict_config, StrictReadCache};
use crate::utils::files::{atomic_write, WriteOptions};
use serde_json::Value;
use std::{io::Write, path::Path};

fn strip_installs(config: &mut Value) -> bool {
    let Some(update) = config.get_mut("update").and_then(Value::as_object_mut) else {
        return false;
    };
    if update.remove("installs").is_none() {
        return false;
    }
    if update.is_empty() {
        if let Some(doc) = config.as_object_mut() {
            doc.remove("update");
        }
    }
    true
}

/// Pass codecs for the local YAML implementation. An unreadable copy remains intact.
pub fn strip_update_installs(
    config_path: &Path,
    supports_file_tooling: bool,
    parse: impl FnOnce(&str) -> Result<Value, String>,
    encode: impl FnOnce(&Value) -> Result<String, String>,
) -> bool {
    if !supports_file_tooling || config_path.is_symlink() || !config_path.is_file() {
        return false;
    }
    let cache = StrictReadCache::default();
    let Ok(mut doc) = require_readable_strict_config(&cache, config_path, parse) else {
        return false;
    };
    if !strip_installs(&mut doc) {
        return false;
    }
    let Ok(text) = encode(&doc) else {
        return false;
    };
    let options = WriteOptions {
        mode: Some(0o600),
        ..Default::default()
    };
    atomic_write(config_path, &options, |file| {
        file.write_all(text.as_bytes())
    })
    .is_ok()
}

/// Callbacks must resolve all configuration relative to the supplied home.
/// This avoids changing the ambient home while other profiles are active.
pub fn migrate_profile_config_if_outdated(
    profile_dir: &Path,
    supports_file_tooling: bool,
    check_version: impl FnOnce(&Path) -> Result<(i64, i64), String>,
    same_version_due: impl FnOnce(&Path) -> Result<bool, String>,
    migrate: impl FnOnce(&Path, bool, bool) -> Result<(), String>,
) -> bool {
    let path = profile_dir.join("config.yaml");
    if !supports_file_tooling || profile_dir.is_symlink() || path.is_symlink() || !path.is_file() {
        return false;
    }
    let Ok((current, latest)) = check_version(profile_dir) else {
        return false;
    };
    if current > latest || (current == latest && !same_version_due(profile_dir).unwrap_or(false)) {
        return false;
    }
    let interactive = false;
    let quiet = true;
    migrate(profile_dir, interactive, quiet).is_ok()
}

crate::hermes_cli::config::readers! {
    Cfg {
        update,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    UpdateCfg {
        installs ["installs"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cfg {
        update,
    }
}

crate::native::inputs::edits! {
    Cfg {
        pop_update remove ["update"] => null,
    }
    UpdateCfg {
        pop_installs remove ["installs"] => null,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::fs;

    #[test]
    fn removes_only_install_scoped_settings() {
        let mut config = json!({"update":{"installs":null},"other":true});
        assert!(strip_installs(&mut config));
        assert_eq!(config, json!({"other":true}));
        let mut config = json!({"update":{"installs":[],"enabled":true}});
        assert!(strip_installs(&mut config));
        assert_eq!(config, json!({"update":{"enabled":true}}));
        assert!(!strip_installs(&mut config));
    }

    #[test]
    fn copy_is_replaced_only_after_successful_encoding_and_migration_is_scoped() {
        let dir = std::env::temp_dir().join(format!("amateras-clone-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("config.yaml");
        let before = r#"{"update":{"installs":[]}}"#;
        fs::write(&path, before).unwrap();
        let parse = |s: &str| serde_json::from_str::<Value>(s).map_err(|e| e.to_string());
        assert!(!strip_update_installs(&path, true, parse, |_| Err(
            "codec".into()
        )));
        assert_eq!(fs::read_to_string(&path).unwrap(), before);
        assert!(strip_update_installs(&path, true, parse, |v| Ok(
            v.to_string()
        )));
        assert_eq!(fs::read_to_string(&path).unwrap(), "{}");
        assert!(migrate_profile_config_if_outdated(
            &dir,
            true,
            |_| Ok((4, 4)),
            |_| Ok(true),
            |home, interactive, quiet| {
                assert_eq!(home, dir.as_path());
                assert!(!interactive && quiet);
                Ok(())
            },
        ));
        assert!(!migrate_profile_config_if_outdated(
            &dir,
            true,
            |_| Ok((5, 4)),
            |_| panic!(),
            |_, _, _| panic!(),
        ));
        fs::remove_dir_all(dir).unwrap();
    }
}
