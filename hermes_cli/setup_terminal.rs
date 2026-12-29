//! Build a terminal setup transaction for a host-approved backend.
use super::terminal_env::{resolve_terminal_env, Env};
use serde_json::{json, Value};
use std::path::Path;

pub const BUILTINS: &[&str] = &[
    "local",
    "docker",
    "modal",
    "ssh",
    "daytona",
    "vercel_sandbox",
];

pub fn read_nearest_vercel_project(start: &Path, approved: bool) -> Env {
    if !approved {
        return Env::new();
    }
    let Ok(path) = start.canonicalize() else {
        return Env::new();
    };
    for dir in path.ancestors().skip(usize::from(path.is_file())) {
        let link = dir.join(".vercel/project.json");
        if !link.exists() {
            continue;
        }
        let Some(data) = std::fs::read_to_string(link)
            .ok()
            .and_then(|s| serde_json::from_str::<Value>(s.trim_start_matches('\u{feff}')).ok())
        else {
            return Env::new();
        };
        return ["projectId", "orgId"]
            .into_iter()
            .filter_map(|k| {
                let s = data[k].as_str()?.trim();
                (!s.is_empty()).then(|| (k.into(), s.into()))
            })
            .collect();
    }
    Env::new()
}

pub struct TerminalSetup {
    pub terminal: Value,
    pub env_changes: Env,
    pub warnings: Vec<&'static str>,
}

/// The caller supplies the approved plugin names and local image defaults.
/// No process is started and no credentials are requested or written.
pub fn setup_terminal_backend(
    current: &Value,
    selection: Option<&str>,
    answers: &Value,
    home: &Path,
    plugins: &[String],
    approve: impl FnOnce(&TerminalSetup) -> bool,
) -> Result<Option<TerminalSetup>, &'static str> {
    let Some(name) = selection else {
        return Ok(None);
    };
    let plugin = plugins.iter().any(|p| p == name);
    if (!BUILTINS.contains(&name) && !plugin)
        || name.is_empty()
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b))
    {
        return Err("unknown terminal backend");
    }
    let mut t = super::terminal_env::normalize_terminal_mapping(current);
    t["backend"] = json!(name);
    let mut warnings = Vec::new();
    let mut changes = json!({"backend":name});
    match name {
        "local" if t["cwd"].is_null() => t["cwd"] = json!(home),
        "docker" | "daytona" | "modal" => {
            let key = format!("{name}_image");
            let image = answers[&key]
                .as_str()
                .or_else(|| t[&key].as_str())
                .unwrap_or_default()
                .trim()
                .to_owned();
            if image.is_empty()
                || image.starts_with('-')
                || image.contains(char::is_whitespace)
                || image.to_ascii_lowercase().contains("nousresearch/")
            {
                return Err("provide an approved sandbox image");
            }
            t[&key] = json!(image);
            if name == "modal" {
                t["modal_mode"] = json!("direct");
                changes["modal_mode"] = json!("direct");
            }
        }
        "vercel_sandbox" => {
            let image = answers["vercel_image"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .or_else(|| t["vercel_image"].as_str())
                .unwrap_or("vercel/sandbox/universal:latest");
            if image.starts_with('-')
                || image.contains(char::is_whitespace)
                || image.to_ascii_lowercase().contains("nousresearch/")
            {
                return Err("invalid sandbox image");
            }
            changes["vercel_image"] = json!(image);
            t["vercel_image"] = changes["vercel_image"].clone();
            if !t["vercel_runtime"].as_str().unwrap_or("").is_empty() {
                warnings.push("vercel_runtime overrides the selected image");
            }
            if !matches!(t["container_disk"].as_i64(), None | Some(0 | 51200)) {
                warnings.push("custom Vercel disk sizing is unsupported");
            }
            t["container_disk"] = json!(51200);
            for (k, default) in [
                ("container_cpu", "1"),
                ("container_memory", "5120"),
                ("container_persistent", "yes"),
            ] {
                let value = answers
                    .get(k)
                    .or_else(|| t.get(k))
                    .map(super::terminal_env::terminal_env_value)
                    .unwrap_or_else(|| default.into());
                let v = value.trim();
                match k {
                    "container_cpu" => {
                        if let Ok(n) = v.parse::<f64>() {
                            if n.is_finite() {
                                t[k] = json!(n);
                            }
                        }
                    }
                    "container_memory" => {
                        if let Ok(n) = v.parse::<i64>() {
                            t[k] = json!(n);
                        }
                    }
                    _ => {
                        t[k] = json!(matches!(
                            v.to_ascii_lowercase().as_str(),
                            "yes" | "true" | "1" | "y"
                        ))
                    }
                }
            }
            for (key, var) in [
                ("projectId", "VERCEL_PROJECT_ID"),
                ("orgId", "VERCEL_TEAM_ID"),
            ] {
                if let Some(v) = answers[key].as_str().filter(|s| !s.trim().is_empty()) {
                    if !v
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
                    {
                        return Err("invalid project identifier");
                    }
                    changes[var] = json!(v);
                }
            }
        }
        "ssh" if !plugin => {
            for k in ["ssh_host", "ssh_user", "ssh_port"] {
                if let Some(v) = answers.get(k) {
                    let s = super::terminal_env::terminal_env_value(v);
                    if s.is_empty() {
                        continue;
                    }
                    if s.starts_with('-')
                        || !s
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"_-.:".contains(&b))
                    {
                        return Err("invalid SSH setting");
                    }
                    if k == "ssh_port" && s.parse::<u16>().unwrap_or(0) == 0 {
                        return Err("invalid SSH port");
                    }
                    changes[k] = json!(s);
                }
            }
        }
        _ => {}
    }
    let mut env_changes = resolve_terminal_env(&changes, &Value::Null, &Env::new(), true).values;
    for var in ["VERCEL_PROJECT_ID", "VERCEL_TEAM_ID"] {
        if let Some(v) = changes[var].as_str() {
            env_changes.insert(var.into(), v.into());
        }
    }
    let setup = TerminalSetup {
        terminal: t,
        env_changes,
        warnings,
    };
    approve(&setup)
        .then_some(Some(setup))
        .ok_or("terminal configuration declined")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decline_or_keep_cannot_change_settings() {
        let p = Path::new("/tmp");
        assert!(
            setup_terminal_backend(&Value::Null, None, &Value::Null, p, &[], |_| panic!())
                .unwrap()
                .is_none()
        );
        assert!(
            setup_terminal_backend(&Value::Null, Some("local"), &Value::Null, p, &[], |_| false)
                .is_err()
        );
    }

    #[test]
    fn resets_unsupported_disk_and_keeps_invalid_cpu_input() {
        let plan = setup_terminal_backend(
            &json!({"container_cpu":4,"container_disk":64}),
            Some("vercel_sandbox"),
            &json!({"container_cpu":"oops","container_persistent":"no"}),
            Path::new("/tmp"),
            &[],
            |_| true,
        )
        .unwrap()
        .unwrap();
        assert_eq!(plan.terminal["container_cpu"], 4);
        assert_eq!(plan.terminal["container_disk"], 51200);
        assert_eq!(plan.terminal["container_persistent"], false);
        assert_eq!(plan.warnings.len(), 1);
    }
}
