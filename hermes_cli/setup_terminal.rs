//! Build a terminal setup transaction for a host-approved backend.
use super::terminal_env::{resolve_terminal_env, Env};
use serde_json::{json, Value};
use std::path::Path;

pub use crate::agent::terminal_env_provider::BUILTINS;
use crate::agent::terminal_env_provider::{valid_backend_name, Resources, SshEndpoint};
use crate::terminal_backends::{backends::BackendRegistry, remote_common::valid_image};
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
    if !valid_backend_name(name)
        || (!BUILTINS.contains(&name) && !plugins.iter().any(|n| n == name))
    {
        return Err("unknown terminal backend");
    }
    if !(current.is_object() || current.is_null()) || !(answers.is_object() || answers.is_null()) {
        return Err("invalid terminal settings");
    }
    let mut t = if current.is_null() {
        json!({})
    } else {
        current.clone()
    };
    let previous = t
        .get("backend")
        .or_else(|| t.get("env_type"))
        .and_then(Value::as_str)
        .unwrap_or("local");
    let switched = previous != name;
    t.as_object_mut().unwrap().remove("env_type");
    t["backend"] = json!(name);
    let mut changes = json!({"backend":name});
    let mut warnings = Vec::new();
    if let Some(cwd) = answers.get("cwd") {
        let s = cwd
            .as_str()
            .filter(|s| !s.trim().is_empty() && !s.chars().any(char::is_control))
            .ok_or("invalid working directory")?;
        t["cwd"] = json!(s);
        changes["cwd"] = json!(s);
    } else if switched || t["cwd"].is_null() {
        let cwd = match name {
            "local" => home
                .to_str()
                .filter(|_| home.is_absolute())
                .ok_or("expected absolute home")?,
            "ssh" => "~",
            "docker" => "/workspace",
            _ => "auto",
        };
        if switched && !t["cwd"].is_null() {
            warnings.push("working directory reset for the selected backend")
        }
        t["cwd"] = json!(cwd);
        changes["cwd"] = json!(cwd);
    }
    for key in ["timeout", "lifetime_seconds"] {
        if let Some(v) = answers.get(key) {
            let n = super::terminal_env::terminal_env_value(v)
                .parse::<u64>()
                .map_err(|_| "invalid terminal duration")?;
            if n == 0 && key == "timeout" {
                return Err("positive timeout required");
            }
            t[key] = json!(n);
            changes[key] = json!(n)
        }
    }
    match name {
        "docker" => {
            let image = answers
                .get("docker_image")
                .unwrap_or(&t["docker_image"])
                .as_str()
                .map(str::trim)
                .filter(|s| valid_image(s))
                .ok_or("provide an approved local image")?
                .to_owned();
            t["docker_image"] = json!(image);
            changes["docker_image"] = json!(image);
            let settings = resource_settings(&t, answers)?;
            for (key, value) in [
                ("container_cpu", json!(settings.cpu)),
                ("container_memory", json!(settings.memory_mb)),
                ("container_disk", json!(settings.disk_mb)),
                ("container_persistent", json!(settings.persistent)),
            ] {
                if answers.get(key).is_some() {
                    t[key] = value.clone();
                    changes[key] = value
                }
            }
        }
        "ssh" => {
            let host = string_setting(&t, answers, "ssh_host", "")?;
            let user = string_setting(&t, answers, "ssh_user", "")?;
            let port = number_setting(&t, answers, "ssh_port", "22")?;
            SshEndpoint {
                host: host.clone(),
                user: user.clone(),
                port,
            }
            .validate()?;
            for (key, value) in [
                ("ssh_host", json!(host)),
                ("ssh_user", json!(user)),
                ("ssh_port", json!(port)),
            ] {
                t[key] = value.clone();
                changes[key] = value;
            }
        }
        _ => (),
    }
    let env_changes = resolve_terminal_env(&changes, &Value::Null, &Env::new(), true).values;
    let setup = TerminalSetup {
        terminal: t,
        env_changes,
        warnings,
    };
    approve(&setup)
        .then_some(Some(setup))
        .ok_or("terminal configuration declined")
}

fn string_setting(
    current: &Value,
    answers: &Value,
    key: &str,
    default: &str,
) -> Result<String, &'static str> {
    answers
        .get(key)
        .or_else(|| current.get(key))
        .map_or(Ok(default.to_owned()), |v| {
            v.as_str()
                .map(|s| s.trim().to_owned())
                .ok_or("expected terminal string")
        })
}
fn number_setting<T: std::str::FromStr>(
    current: &Value,
    answers: &Value,
    key: &str,
    default: &str,
) -> Result<T, &'static str> {
    answers
        .get(key)
        .or_else(|| current.get(key))
        .map(super::terminal_env::terminal_env_value)
        .as_deref()
        .unwrap_or(default)
        .parse()
        .map_err(|_| "invalid numeric terminal setting")
}
fn resource_settings(current: &Value, answers: &Value) -> Result<Resources, &'static str> {
    let persistent = answers
        .get("container_persistent")
        .or_else(|| current.get("container_persistent"))
        .map(super::terminal_env::terminal_env_value)
        .unwrap_or_else(|| "true".into());
    let limits = Resources {
        cpu: number_setting(current, answers, "container_cpu", "1")?,
        memory_mb: number_setting(current, answers, "container_memory", "5120")?,
        disk_mb: number_setting(current, answers, "container_disk", "51200")?,
        persistent: crate::terminal_backends::config::parse_switch(&persistent)?,
    };
    limits.validate()?;
    Ok(limits)
}

/// Commit only the reviewed terminal section to the exact profile version.
pub fn save_terminal_setup(
    home: &Path,
    registry: &BackendRegistry,
    name: &str,
    answers: &Value,
    approve: impl FnOnce(&TerminalSetup) -> bool,
) -> Result<super::config_backend::WriteReceipt, String> {
    use super::config_backend::{parse, read_versioned, update_config};
    let (source, version) = read_versioned(home)?;
    let doc = parse(&source)?;
    let plugins = registry.plugin_names();
    let plan = setup_terminal_backend(
        &doc["terminal"],
        Some(name),
        answers,
        home,
        &plugins,
        approve,
    )?
    .ok_or("terminal setup cancelled")?;
    update_config(home, version, |doc| {
        doc["terminal"] = plan.terminal;
        Ok(())
    })
}

const USAGE:&str="amateras setup terminal [--list | BACKEND [options] [--apply]]\n  --cwd PATH  --timeout SECONDS  --lifetime-seconds SECONDS\n  ssh: --host HOST [--user USER] [--port PORT]\n  docker: --image IMAGE [--cpu N] [--memory MB] [--disk MB] [--persistent BOOL]";

fn parse_options(backend: &str, words: &[&str]) -> Result<(Value, bool), String> {
    let mut fields = json!({});
    let mut apply = false;
    let mut args = words.iter().copied();
    while let Some(option) = args.next() {
        if option == "--apply" {
            if apply {
                return Err("duplicate --apply".into());
            }
            apply = true;
            continue;
        }
        let key = match (backend, option) {
            (_, "--cwd") => "cwd",
            (_, "--timeout") => "timeout",
            (_, "--lifetime-seconds") => "lifetime_seconds",
            ("ssh", "--host") => "ssh_host",
            ("ssh", "--port") => "ssh_port",
            ("ssh", "--user") => "ssh_user",
            ("docker", "--image") => "docker_image",
            ("docker", "--cpu") => "container_cpu",
            ("docker", "--memory") => "container_memory",
            ("docker", "--disk") => "container_disk",
            ("docker", "--persistent") => "container_persistent",
            _ => return Err("unsupported option for selected terminal backend".into()),
        };
        if fields.get(key).is_some() {
            return Err("duplicate terminal option".into());
        }
        let value = args
            .next()
            .filter(|s| !s.starts_with("--") && !s.trim().is_empty())
            .ok_or("missing terminal option value")?;
        fields[key] = json!(value)
    }
    Ok((fields, apply))
}

pub fn terminal_command(
    home: &Path,
    registry: &BackendRegistry,
    args: &[&str],
) -> Result<String, String> {
    use super::config_backend::{parse, read_versioned, update_config};
    if matches!(args, ["--help"] | ["-h"]) {
        return Ok(USAGE.into());
    }
    let (source, version) = read_versioned(home)?;
    let doc = parse(&source)?;
    let current = doc["terminal"]
        .get("backend")
        .or_else(|| doc["terminal"].get("env_type"))
        .and_then(Value::as_str)
        .unwrap_or("local");
    let plugins = registry.plugin_names();
    if args.is_empty() || args == ["--list"] {
        let mut rows = Vec::new();
        for name in BUILTINS
            .iter()
            .copied()
            .chain(plugins.iter().map(String::as_str))
        {
            let marker = if name == current { "*" } else { " " };
            let origin = if BUILTINS.contains(&name) {
                "built-in"
            } else {
                "plugin"
            };
            rows.push(format!("{marker} {name} ({origin})"))
        }
        if !BUILTINS.contains(&current) && !plugins.iter().any(|p| p == current) {
            rows.push("* unregistered backend (no local fallback)".into())
        }
        return Ok(rows.join("\n"));
    }
    let (answers, apply) = parse_options(args[0], &args[1..])?;
    let plan = setup_terminal_backend(
        &doc["terminal"],
        Some(args[0]),
        &answers,
        home,
        &plugins,
        |_| true,
    )?
    .ok_or("setup cancelled")?;
    let mut summary = format!("terminal.backend = {}", args[0]);
    for warning in &plan.warnings {
        summary.push_str(&format!("\n{warning}"))
    }
    if !apply {
        return Ok(format!("{summary}\nPreview only. Use --apply to save."));
    }
    let receipt = update_config(home, version, |doc| {
        doc["terminal"] = plan.terminal;
        Ok(())
    })?;
    Ok(format!(
        "{summary}\n{}",
        if receipt.changed {
            "Saved config.yaml"
        } else {
            "No changes"
        }
    ))
}
pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new("USER", InputType::Text, None)]
};

crate::hermes_cli::config::readers! {
    Config {
        terminal_modal_mode ["terminal", "modal_mode"],
        terminal_backend ["terminal", "backend"] => "local",
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Terminal {
        container_disk => 51200,
        container_persistent => true,
        vercel_image,
        vercel_runtime,
    }
}

crate::native::inputs::required! {
    Config {
        terminal,
    }
    Terminal {
        vercel_runtime,
    }
}

crate::native::inputs::edits! {
    Config {
        setdefault_proxy insert ["proxy"] => {},
        setdefault_terminal insert ["terminal"] => {},
    }
    ProxyCfg {
        setdefault_enforce_on_docker insert ["enforce_on_docker"] => true,
    }
}

crate::native::inputs::assign! {
    ProxyCfg {
        set_enabled ["enabled"] => true,
    }
    Terminal {
        set_container_disk ["container_disk"] => 51200,
        set_container_persistent ["container_persistent"],
        set_vercel_image ["vercel_image"],
    }
}

crate::native::inputs::checks! {
    Terminal {
        has_vercel_runtime ["vercel_runtime"] truthy,
    }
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
}
