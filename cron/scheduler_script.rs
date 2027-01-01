use super::{
    env_settings::{cron_env_setting, Environment},
    script_reader::read_script,
};
use serde_json::Value;
use std::path::{Path, PathBuf};

pub const DEFAULT_SCRIPT_TIMEOUT: u64 = 3600;
pub const DEFAULT_MEDIA_SEND_TIMEOUT: u64 = 300;

fn positive_int(raw: &str) -> Option<u64> {
    let n = raw.trim().parse::<f64>().ok()?;
    (n.is_finite() && n >= 1.0 && n < u64::MAX as f64).then_some(n as u64)
}

fn setting<T>(
    scope: Environment<'_>,
    config: &Value,
    name: &str,
    key: &str,
    parse: impl Fn(&str) -> Option<T>,
) -> Option<T> {
    parse(cron_env_setting(scope, name, "").trim()).or_else(|| {
        let raw = &config["cron"][key];
        if let Some(s) = raw.as_str() {
            parse(s.trim())
        } else {
            parse(&raw.to_string())
        }
    })
}

pub fn get_script_timeout(scope: Environment<'_>, config: &Value) -> u64 {
    setting(
        scope,
        config,
        "AMATERAS_CRON_SCRIPT_TIMEOUT",
        "script_timeout_seconds",
        positive_int,
    )
    .unwrap_or(DEFAULT_SCRIPT_TIMEOUT)
}

pub fn get_media_send_timeout(scope: Environment<'_>, config: &Value) -> u64 {
    setting(
        scope,
        config,
        "AMATERAS_CRON_MEDIA_SEND_TIMEOUT",
        "media_send_timeout_seconds",
        positive_int,
    )
    .unwrap_or(DEFAULT_MEDIA_SEND_TIMEOUT)
}

pub fn get_session_db_timeout(scope: Environment<'_>, config: &Value) -> f64 {
    setting(
        scope,
        config,
        "AMATERAS_CRON_SESSION_DB_TIMEOUT",
        "session_db_timeout_seconds",
        |s| s.parse::<f64>().ok().filter(|n| n.is_finite()),
    )
    .unwrap_or(10.0)
}

pub fn resolve_script_path(home: &Path, name: &str) -> Result<PathBuf, String> {
    if name.contains('\0') {
        return Err("Blocked: script path contains a NUL byte".into());
    }
    let root = home.join("scripts");
    if root.is_symlink() {
        return Err("Blocked: scripts directory is a symlink".into());
    }
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(&root).map_err(|e| e.to_string())?;
    let root = root.canonicalize().map_err(|e| e.to_string())?;
    let requested = if let Some(rest) = name.strip_prefix("~/") {
        PathBuf::from(std::env::var_os("HOME").ok_or("Missing HOME")?).join(rest)
    } else {
        root.join(name)
    };
    let path = requested
        .canonicalize()
        .map_err(|_| format!("Script not found: {}", requested.display()))?;
    if !path.starts_with(&root) {
        return Err(format!(
            "Blocked: script path resolves outside the scripts directory ({}): {name:?}",
            root.display()
        ));
    }
    if !path.is_file() {
        return Err(format!("Script path is not a file: {}", path.display()));
    }
    Ok(path)
}

pub fn inspect_script(home: &Path, name: &str, limit: usize) -> Result<Vec<u8>, String> {
    Ok(read_script(&resolve_script_path(home, name)?, limit))
}

crate::hermes_cli::config::readers! {
    Cfg {
        cron => {},
        home => "",
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Job {
        id || "",
        interpreter,
        run_claim,
        schedule,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Cfg {
        uv ["uv"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cfg {
        cron => {},
        home => "",
    }
    Claim {
        by || "",
    }
    EnvOverlay {
        pythonpath ["PYTHONPATH"] => "",
        virtual_env ["VIRTUAL_ENV"] => "",
    }
    Schedule {
        kind,
    }
}

crate::native::inputs::assign! {
    EnvOverlay {
        set_pythonpath ["PYTHONPATH"],
        set_virtual_env ["VIRTUAL_ENV"],
    }
}

crate::native::inputs::checks! {
    Schedule {
        kind_is_once ["kind"] eq => "once",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn environment_precedes_valid_config() {
        let vars = std::collections::HashMap::from([
            ("AMATERAS_CRON_SCRIPT_TIMEOUT".into(), " 42.5 ".into()),
            ("AMATERAS_CRON_MEDIA_SEND_TIMEOUT".into(), "0".into()),
        ]);
        let cfg = serde_json::json!({"cron":{"script_timeout_seconds":5,"media_send_timeout_seconds":32}});
        assert_eq!(get_script_timeout(Environment::Profile(&vars), &cfg), 42);
        assert_eq!(
            get_media_send_timeout(Environment::Profile(&vars), &cfg),
            32
        );
        assert_eq!(
            get_session_db_timeout(Environment::Profile(&vars), &cfg),
            10.0
        );
    }
    #[test]
    fn only_regular_files_inside_profile() {
        let dir = std::env::temp_dir().join(format!("amateras-cron-script-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("outside"), "private").unwrap();
        assert!(resolve_script_path(&dir, "../outside").is_err());
        std::fs::write(dir.join("scripts/ok"), "safe").unwrap();
        assert_eq!(inspect_script(&dir, "ok", 4).unwrap(), b"Tsafe");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
