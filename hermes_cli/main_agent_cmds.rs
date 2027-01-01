//! Local command handlers. Configuration changes are returned to the caller for persistence.
use super::subcommands::{_shared::Parsed, memory};
use crate::{amateras_constants::get_amateras_home, utils::files::file_signature};
use serde_json::{json, Value};
use std::{fs, io, path::Path};

fn local_dir(path: &Path) -> Result<bool, String> {
    match path.symlink_metadata() {
        Ok(meta) if meta.is_dir() => Ok(true),
        Ok(_) => Err("expected a local directory".into()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.to_string()),
    }
}

pub fn memory_reset(home: &Path, target: &str, confirmed: bool) -> Result<String, String> {
    let names: &[&str] = match target {
        "all" => &["MEMORY.md", "USER.md"],
        "memory" => &["MEMORY.md"],
        "user" => &["USER.md"],
        _ => return Err("invalid memory target".into()),
    };
    let dir = home.join("memories");
    let mut plan = Vec::new();
    if local_dir(home)? && local_dir(&dir)? {
        for name in names {
            match dir.join(name).symlink_metadata() {
                Ok(meta) if meta.is_file() => plan.push((*name, meta.len(), file_signature(&meta))),
                Ok(_) => return Err(format!("refusing non-regular file {name}")),
                Err(e) if e.kind() == io::ErrorKind::NotFound => (),
                Err(e) => return Err(e.to_string()),
            }
        }
    }
    if plan.is_empty() {
        return Ok("Nothing to reset — no memory files found.".into());
    }
    let mut out = String::new();
    if !confirmed {
        for (name, size, _) in plan {
            out.push_str(&format!("{name} — {size} bytes\n"));
        }
        out.push_str("No files deleted. Confirm permanent deletion with --yes.");
        return Ok(out);
    }
    for (name, _, sig) in plan {
        let path = dir.join(name);
        let meta = path.symlink_metadata().map_err(|e| e.to_string())?;
        if !local_dir(home)? || !local_dir(&dir)? || !meta.is_file() || file_signature(&meta) != sig
        {
            return Err(format!("memory target changed: {name}"));
        }
        fs::remove_file(path).map_err(|e| e.to_string())?;
        out.push_str(&format!("Deleted {name}\n"));
    }
    out.push_str("Memory reset complete.");
    Ok(out)
}

pub fn run(words: &[&str]) -> Result<String, (i32, String)> {
    match memory::parse(words).map_err(|e| (2, e))? {
        Parsed::Help(text) => Ok(text),
        Parsed::Args(args) if args["memory_command"] == "reset" => {
            let home = get_amateras_home().map_err(|e| (1, e))?;
            let target = args["target"]
                .as_str()
                .ok_or((2, "missing target".into()))?;
            memory_reset(&home, target, args["yes"] == true).map_err(|e| (1, e))
        }
        _ => Err((2, "requires a configured memory host".into())),
    }
}

pub fn memory_off(config: &mut Value) -> Result<(), &'static str> {
    if !config.is_object() {
        return Err("invalid config");
    }
    if !config["memory"].is_object() {
        config["memory"] = json!({});
    }
    config["memory"]["provider"] = json!("");
    Ok(())
}

pub fn acp_flags(args: &Value) -> Vec<&'static str> {
    [
        ("acp_version", "--version"),
        ("check", "--check"),
        ("setup", "--setup"),
        ("setup_browser", "--setup-browser"),
        ("assume_yes", "--yes"),
    ]
    .into_iter()
    .filter_map(|(k, v)| (args[k] == true).then_some(v))
    .collect()
}

pub fn monitoring_status(config: &Value, sdk_installed: bool) -> String {
    let mon = &config["monitoring"];
    let health = &mon["gateway_health_export"];
    let otlp = &mon["export"]["otlp"];
    let mut out = "Gateway monitoring\n".to_owned();
    if health["enabled"] == true {
        out.push_str("Health export: enabled\n");
        for (label, flag, interval, default) in [
            ("Metrics", "metrics_enabled", "export_interval_seconds", 60),
            (
                "Warning/error logs",
                "warning_error_events_enabled",
                "logs_export_interval_seconds",
                5,
            ),
        ] {
            let state = if health[flag] == false { "off" } else { "on" };
            let secs = health[interval].as_u64().unwrap_or(default);
            out.push_str(&format!("{label}: {state} (interval {secs}s)\n"));
        }
        let diagnostic = if health["diagnostic_events_enabled"] == false {
            "off"
        } else {
            "on"
        };
        out.push_str(&format!(
            "Diagnostic events: {diagnostic}\nContent safety: always on\n"
        ));
    } else {
        out.push_str("Health export: disabled\n");
    }
    let configured =
        otlp["enabled"] == true && otlp["endpoint"].as_str().is_some_and(|s| !s.is_empty());
    out.push_str(if configured {
        "OTLP endpoint: configured\n"
    } else {
        "OTLP endpoint: not configured\n"
    });
    out.push_str(if sdk_installed {
        "OTel SDK: installed\n"
    } else {
        "OTel SDK: not installed\n"
    });
    out.push_str("Scope: gateway service health and redacted diagnostics only.");
    out
}

pub fn set_project_trust(config: &mut Value, path: &Path, trust: bool) -> Result<bool, String> {
    let root = path.canonicalize().map_err(|e| e.to_string())?;
    if !root.is_dir() || !config.is_object() {
        return Err("invalid project directory or config".into());
    }
    let name = root.to_str().ok_or("non-UTF8 project root")?;
    let mut skills = config["skills"].clone();
    if skills.is_null() {
        skills = json!({});
    }
    if !skills.is_object() {
        return Err("invalid skills config".into());
    }
    let mut list = match &skills["trusted_project_dirs"] {
        Value::Null => vec![],
        Value::String(s) => vec![json!(s)],
        Value::Array(v) if v.iter().all(Value::is_string) => v.clone(),
        _ => return Err("invalid trust list".into()),
    };
    let same = |item: &Value| {
        let p = Path::new(item.as_str().unwrap_or_default());
        p == root.as_path() || (p.is_absolute() && p.canonicalize().is_ok_and(|r| r == root))
    };
    if list.iter().any(&same) == trust {
        return Ok(false);
    }
    if trust {
        list.push(json!(name));
    } else {
        list.retain(|item| !same(item));
    }
    skills["trusted_project_dirs"] = Value::Array(list);
    config["skills"] = skills;
    Ok(true)
}

crate::hermes_cli::config::readers! {
    Config {
        memory,
    }
    SkillsCfg {
        trusted_project_dirs,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    SkillsCfg {
        trusted_project_dirs || [],
    }
}

crate::native::inputs::required! {
    Config {
        memory,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Config {
        memory,
    }
    Gh {
        diagnostic_events_enabled => true,
        enabled,
        export_interval_seconds => 60,
        logs_export_interval_seconds => 5,
        metrics_enabled => true,
        warning_error_events_enabled => true,
    }
    Mon {
        export,
        gateway_health_export,
    }
    Otlp {
        enabled,
        endpoint || "",
    }
}

crate::native::inputs::edits! {
    Config {
        setdefault_skills insert ["skills"] => {},
    }
}

crate::native::inputs::assign! {
    Config {
        set_memory ["memory"] => {},
    }
    SkillsCfg {
        set_trusted_project_dirs ["trusted_project_dirs"],
    }
}

crate::native::inputs::checks! {
    Gh {
        has_enabled ["enabled"] truthy,
    }
    Otlp {
        has_enabled ["enabled"] truthy,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_and_selective_reset() {
        let root = std::env::temp_dir().join(format!(
            "amateras-mem-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        fs::create_dir(&root).unwrap();
        let dir = root.join("memories");
        fs::create_dir(&dir).unwrap();
        for name in ["MEMORY.md", "USER.md"] {
            fs::write(dir.join(name), "data").unwrap();
        }
        assert!(memory_reset(&root, "all", false).unwrap().contains("--yes"));
        assert!(memory_reset(&root, "../data", true).is_err());
        memory_reset(&root, "user", true).unwrap();
        assert!(dir.join("MEMORY.md").exists());
        assert!(!dir.join("USER.md").exists());
        fs::remove_file(dir.join("MEMORY.md")).unwrap();
        fs::remove_dir(dir).unwrap();
        fs::remove_dir(root).unwrap();
    }

    #[test]
    fn settings_and_status() {
        let mut cfg = json!({"memory":{"provider":"old","capacity":100},
            "monitoring":{"export":{"otlp":{"enabled":true,"endpoint":"hidden"}}}});
        memory_off(&mut cfg).unwrap();
        assert_eq!(cfg["memory"]["capacity"], 100);
        assert_eq!(cfg["memory"]["provider"], "");
        assert!(!monitoring_status(&cfg, false).contains("hidden"));
        assert_eq!(
            acp_flags(&json!({"check":true,"assume_yes":true})),
            ["--check", "--yes"]
        );
    }
}
