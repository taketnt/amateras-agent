//! Explicit terminal policy passed with a task, including across thread hops.
use super::hosted_scope::SandboxIdentity;
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::OnceLock,
};

pub type Variables = BTreeMap<String, String>;
#[derive(Clone)]
pub struct TerminalScope {
    home: PathBuf,
    owner: Option<SandboxIdentity>,
    task: Option<String>,
    values: Variables,
}
impl TerminalScope {
    pub fn home(&self) -> &Path {
        &self.home
    }
    pub fn owner(&self) -> Option<&SandboxIdentity> {
        self.owner.as_ref()
    }
    pub fn bound_terminal_task(&self) -> Option<&str> {
        self.task.as_deref()
    }
    pub fn bind_terminal_task(&self, id: Option<&str>) -> Self {
        let mut bound = self.clone();
        bound.task = id.map(str::to_owned);
        bound
    }
    pub fn terminal_env<'a>(&'a self, name: &str, default: &'a str) -> &'a str {
        self.values.get(name).map(String::as_str).unwrap_or(default)
    }
    pub fn terminal_bool(&self, name: &str, default: bool) -> bool {
        self.values
            .get(name)
            .map(|v| matches!(v.to_ascii_lowercase().as_str(), "1" | "yes" | "true"))
            .unwrap_or(default)
    }
    pub fn set_terminal_scope(&self, mut policy: Self) -> Result<Self, &'static str> {
        if self.owner != policy.owner || (self.owner.is_some() && self.home != policy.home) {
            return Err("Terminal profile switch refused");
        }
        policy.task = self.task.clone();
        Ok(policy)
    }
}
#[derive(Default)]
pub struct DeferredTerminalPolicy(OnceLock<Result<TerminalScope, String>>);
impl DeferredTerminalPolicy {
    pub fn resolve(
        &self,
        build: impl FnOnce() -> Result<TerminalScope, String>,
    ) -> Result<&TerminalScope, &str> {
        self.0.get_or_init(build).as_ref().map_err(String::as_str)
    }
}
fn allowed(key: &str) -> bool {
    key == "ENV"
        || (key.bytes().all(|b| !b.is_ascii_lowercase())
            && crate::hermes_cli::terminal_env::KEYS
                .iter()
                .any(|entry| *entry != "backend" && entry.eq_ignore_ascii_case(key)))
}
fn reset_directory_on_switch(env: &mut Variables, next: Option<&str>) {
    if let Some(name) = next {
        if env.get("TERMINAL_ENV").is_some_and(|old| old != name) {
            env.remove("TERMINAL_CWD");
        }
    }
}
fn apply(env: &mut Variables, mapping: &Value) {
    if let Some(fields) = mapping.as_object() {
        reset_directory_on_switch(
            env,
            fields
                .get("backend")
                .or_else(|| fields.get("env_type"))
                .and_then(Value::as_str),
        );
        for (key, value) in fields {
            if value.is_null() || (key == "env_type" && fields.contains_key("backend")) {
                continue;
            }
            let name = if matches!(key.as_str(), "backend" | "env_type") {
                "ENV".into()
            } else {
                key.to_ascii_uppercase()
            };
            if !allowed(&name) {
                continue;
            }
            let text = value
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| value.to_string());
            if name == "CWD" && matches!(text.trim(), "." | "auto" | "cwd") {
                env.remove("TERMINAL_CWD");
                continue;
            }
            env.insert(format!("TERMINAL_{name}"), text);
        }
    }
}
pub fn default_terminal_scope(
    home: &Path,
    defaults: &Value,
    managed: &Value,
) -> Result<TerminalScope, String> {
    build_profile_terminal_scope(
        home,
        None,
        defaults,
        &Variables::new(),
        &Variables::new(),
        &json!({}),
        managed,
    )
}
/// The host supplies parsed documents, never a process-wide environment fallback.
pub fn build_profile_terminal_scope(
    home: &Path,
    owner: Option<SandboxIdentity>,
    defaults: &Value,
    dotenv: &Variables,
    overlay: &Variables,
    config: &Value,
    managed: &Value,
) -> Result<TerminalScope, String> {
    if !home.is_absolute() || !config.is_object() || !managed.is_object() || !defaults.is_object() {
        return Err("Invalid terminal profile".into());
    }
    let mut values = Variables::new();
    apply(
        &mut values,
        &json!({"backend":"local","ssh_host":"","ssh_user":"","ssh_port":22,"docker_orphan_reaper":true,
        "docker_persist_across_processes":true,"sandbox_dir":"","lifetime_seconds":300,"docker_shared_container_key":"","home_mode":"auto"}),
    );
    apply(&mut values, defaults);
    let mut pinned = dotenv.contains_key("TERMINAL_DOCKER_IMAGE")
        || overlay
            .get("TERMINAL_DOCKER_IMAGE")
            .is_some_and(|s| Some(s) != values.get("TERMINAL_DOCKER_IMAGE"));
    for layer in [dotenv, overlay] {
        reset_directory_on_switch(&mut values, layer.get("TERMINAL_ENV").map(String::as_str));
        for (k, v) in layer {
            if k.strip_prefix("TERMINAL_").is_some_and(allowed) {
                values.insert(k.clone(), v.clone());
            }
        }
    }
    for doc in [config, managed] {
        if let Some(settings) = doc.get("terminal") {
            if !settings.is_object() {
                return Err("Expected terminal configuration mapping".into());
            }
            pinned |= !settings["docker_image"].is_null();
            apply(&mut values, settings);
        }
    }
    values.insert(
        "TERMINAL_DOCKER_IMAGE_PINNED".into(),
        if pinned { "1" } else { "0" }.into(),
    );
    let backend = values.get("TERMINAL_ENV").map(String::as_str).unwrap_or("");
    if !crate::agent::terminal_env_provider::valid_backend_name(backend)
        || (owner.is_some()
            && matches!(
                backend.trim().to_ascii_lowercase().as_str(),
                "local" | "ssh" | "docker"
            ))
    {
        return Err("Hosted sandbox required or invalid backend".into());
    }
    let fallback = match backend {
        "ssh" => "~",
        b if super::config::is_container_backend(b) => "/workspace",
        "local" => home.to_str().unwrap_or(""),
        _ => "",
    };
    if !fallback.is_empty() && values.get("TERMINAL_CWD").is_none_or(|s| s.is_empty()) {
        values.insert("TERMINAL_CWD".into(), fallback.into());
    }
    Ok(TerminalScope {
        home: home.into(),
        owner,
        task: None,
        values,
    })
}

/// Load only the requested profile. Managed settings are supplied by the host,
/// not read from arbitrary paths in the user document.
pub fn load_profile_terminal_scope(
    home: &Path,
    owner: Option<SandboxIdentity>,
    dotenv: &Variables,
    overlay: &Variables,
    managed: &Value,
) -> Result<TerminalScope, String> {
    use crate::hermes_cli::{config_backend::read_config_doc, config_defaults::default_config};
    if !home.is_absolute() || home.is_symlink() {
        return Err("invalid terminal profile directory".into());
    }
    let raw = read_config_doc(home)?;
    build_profile_terminal_scope(
        home,
        owner,
        &default_config()["terminal"],
        dotenv,
        overlay,
        &raw,
        managed,
    )
}

crate::native::failure::named! {
    TerminalPolicyUnavailable: ["Exception"],
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Raw {
        terminal,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Dotenv {
        terminal_docker_image ["TERMINAL_DOCKER_IMAGE"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    EnvOverlay {
        terminal_docker_image ["TERMINAL_DOCKER_IMAGE"],
    }
    ManagedTerminal {
        docker_image,
    }
    RawTerminal {
        docker_image,
    }
    Scope {
        terminal_cwd ["TERMINAL_CWD"],
        terminal_env ["TERMINAL_ENV"] => "",
    }
}

crate::native::inputs::assign! {
    Scope {
        set_terminal_cwd ["TERMINAL_CWD"],
        set_terminal_docker_image_pinned ["TERMINAL_DOCKER_IMAGE_PINNED"],
    }
}

crate::native::inputs::checks! {
    ManagedTerminal {
        docker_image_is_not_null ["docker_image"] ne => null,
    }
    RawTerminal {
        docker_image_is_not_null ["docker_image"] ne => null,
    }
    Scope {
        has_terminal_cwd ["TERMINAL_CWD"] truthy,
    }
}
