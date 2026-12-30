//! Local-only configuration layers. No backend initialization, writes or remote lookups.
use super::config_env_refs::{expand_env_vars, EnvRefs};
use serde_json::{json, Value};
use std::{fs, io, path::Path};

fn read_layer(
    path: &Path,
    parse: &impl Fn(&str) -> Result<Value, String>,
) -> Result<Value, String> {
    let metadata = match fs::metadata(path) {
        Ok(metadata) => metadata,
        Err(e) if e.kind() == io::ErrorKind::NotFound && !path.is_symlink() => {
            return Ok(json!({}));
        }
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    if !metadata.is_file() {
        return Err(format!("{} is not a configuration file", path.display()));
    }
    let text = fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    if text.trim().is_empty() {
        return Ok(json!({}));
    }
    match parse(text)? {
        Value::Null => Ok(json!({})),
        document @ Value::Object(_) => Ok(document),
        _ => Err(format!("{}: expected a mapping", path.display())),
    }
}

fn merge(base: &mut Value, overlay: Value) {
    match (base, overlay) {
        (Value::Object(map), Value::Object(fields)) => {
            for (key, value) in fields {
                merge(map.entry(key).or_insert(Value::Null), value);
            }
        }
        (Value::Object(_), Value::Null) => {}
        (slot, value) => *slot = value,
    }
}

fn promote(model: &mut Value) {
    if let Some(name) = model.as_str() {
        *model = json!({"default":name});
    }
}

pub fn read_yaml_layers(
    home: &Path,
    strict_managed: bool,
    env: &EnvRefs<'_>,
    managed_path: Option<&Path>,
    parse: impl Fn(&str) -> Result<Value, String>,
) -> Result<Value, String> {
    let user = read_layer(&home.join("config.yaml"), &parse)?;
    // Only the managed layer translates legacy root keys before merging.
    let mut result = expand_env_vars(&user, env);
    let Some(path) = managed_path else {
        return Ok(result);
    };
    let mut managed = match read_layer(path, &parse) {
        Ok(layer) => super::config_model_section::normalize_root_model_keys(&expand_env_vars(
            &layer,
            &EnvRefs::process(),
        )),
        Err(_) if !strict_managed => return Ok(result),
        Err(error) => return Err(error),
    };
    if managed["model"].is_string() {
        promote(&mut managed["model"]);
    }
    if managed["model"].is_object() && result["model"].is_string() {
        promote(&mut result["model"]);
    }
    merge(&mut result, managed);
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::super::config_env_refs::Environment;
    use super::*;

    #[test]
    fn absent_user_still_honors_policy_and_invalid_input_fails() -> io::Result<()> {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let home = std::env::temp_dir().join(format!(
            "amateras-layers-{}-{}-{}",
            std::process::id(),
            crate::cron::jobs_time::now_epoch(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&home)?;
        let user = home.join("config.yaml");
        let admin = home.join("managed.yaml");
        let staged = Environment::from([("LOCAL".into(), "demo".into())]);
        let read = |strict| {
            read_yaml_layers(
                &home,
                strict,
                &EnvRefs::refs_read_from(&staged),
                Some(&admin),
                |s| serde_json::from_str(s).map_err(|_| "invalid document".to_owned()),
            )
        };
        fs::write(
            &admin,
            r#"{"model":{"provider":"custom"},"nested":{"x":3},"section":null}"#,
        )?;
        assert_eq!(read(true).unwrap()["model"]["provider"], "custom");
        assert!(!user.exists());
        fs::write(
            &user,
            r#"{"model":"${LOCAL}","nested":{"x":1,"y":2},"section":{"role":"a"}}"#,
        )?;
        let config = read(true).unwrap();
        assert_eq!(
            config["model"],
            json!({"provider":"custom","default":"demo"})
        );
        assert_eq!(config["nested"], json!({"x":3,"y":2}));
        assert_eq!(config["section"]["role"], "a");
        fs::write(&admin, "false")?;
        assert!(read(true).is_err());
        assert_eq!(read(false).unwrap()["model"], "demo");
        fs::write(&user, r#"{"model":"${LOCAL}","provider":"local"}"#)?;
        let unmodified = read(false).unwrap();
        fs::write(&admin, r#"{"model":"managed"}"#)?;
        let overlaid = read(true).unwrap();
        fs::write(&user, "{")?;
        assert!(read(false).is_err());
        assert!(!home.join("state.db").exists());
        fs::remove_dir_all(home)?;
        assert_eq!(unmodified, json!({"model":"demo","provider":"local"}));
        assert_eq!(
            overlaid,
            json!({"model":{"default":"managed"},"provider":"local"})
        );
        Ok(())
    }
}
