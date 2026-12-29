//! Local file backend. Only JSON documents (a YAML subset) can be edited here.
use super::{
    config_backend_selection::selected_backend_name,
    config_store::{ConfigStore, OnReadError},
    runtime_state::config_write_locks,
};
use crate::utils::files::{atomic_json_write_with, WriteOptions};
use serde_json::{json, Value};
use std::{env, fs, io, path::Path};

pub fn user_config_ignored() -> bool {
    env::var_os("AMATERAS_IGNORE_USER_CONFIG").is_some_and(|v| v == "1")
}

pub fn require_file_tooling() -> Result<(), String> {
    let name = selected_backend_name(|| {}, |key| env::var(key).ok());
    if name != "file" {
        return Err("This action requires local file configuration".into());
    }
    Ok(())
}

fn parse(text: &str) -> Result<Value, String> {
    serde_json::from_str(text).map_err(|_| "only JSON syntax in config.yaml is supported".into())
}

pub fn read_config_doc(home: &Path) -> Result<Value, String> {
    require_file_tooling()?;
    if user_config_ignored() {
        return Ok(json!({}));
    }
    read_local(&mut ConfigStore::for_home(home))
}

fn read_local(store: &mut ConfigStore) -> Result<Value, String> {
    if store.config_path().is_symlink() {
        return Err("Refusing a symbolic link at config.yaml".into());
    }
    Ok(store.read_raw(OnReadError::Raise, parse)?.value)
}

fn snapshot(path: &Path) -> io::Result<Option<Vec<u8>>> {
    match fs::symlink_metadata(path) {
        Ok(m) if m.is_file() => fs::read(path).map(Some),
        Ok(_) => Err(io::Error::other("expected a regular config file")),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

pub fn write_changes(
    home: &Path,
    edit: impl FnOnce(&mut Value) -> Result<(), String>,
) -> Result<(), String> {
    require_file_tooling()?;
    if user_config_ignored() {
        return Err("User config is ignored, refusing to write".into());
    }
    write_local(home, edit)
}

fn write_local(
    home: &Path,
    edit: impl FnOnce(&mut Value) -> Result<(), String>,
) -> Result<(), String> {
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder
        .recursive(true)
        .create(home)
        .map_err(|e| e.to_string())?;
    let mut store = ConfigStore::for_home(home);
    let path = store.config_path().to_owned();
    let _locks = config_write_locks(&[&path]).map_err(|e| format!("config lock: {e}"))?;
    let before = snapshot(&path).map_err(|e| e.to_string())?;
    let mut doc = read_local(&mut store)?;
    let previous = doc.clone();
    edit(&mut doc)?;
    super::config_credential_values::refuse_redacted_config_credentials(&doc, &previous)?;
    if !doc.is_object() {
        return Err("Expected a configuration mapping".into());
    }
    let unchanged = || {
        if snapshot(&path)? != before {
            return Err(io::Error::other("config changed while editing"));
        }
        Ok(())
    };
    let options = WriteOptions {
        mode: Some(0o600),
        fsync_dir: true,
        before_replace: Some(&unchanged),
        ..Default::default()
    };
    atomic_json_write_with(&path, &doc, &options, false, true).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_invalid_and_concurrent_edits() {
        let home = env::temp_dir().join(format!("amateras-backend-test-{}", std::process::id()));
        fs::create_dir(&home).unwrap();
        let file = home.join("config.yaml");
        write_local(&home, |doc| {
            doc["a"] = json!(3);
            Ok(())
        })
        .unwrap();
        assert_eq!(
            read_local(&mut ConfigStore::for_home(&home)).unwrap()["a"],
            3
        );
        assert!(write_local(&home, |_| {
            fs::write(&file, "x: 4").unwrap();
            Ok(())
        })
        .is_err());
        assert!(write_local(&home, |_| Ok(())).is_err());
        assert_eq!(fs::read_to_string(file).unwrap(), "x: 4");
        fs::remove_dir_all(home).unwrap();
    }
}
