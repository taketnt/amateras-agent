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
    matches!(
        key,
        "ENV"
            | "DEGRADED_MODE"
            | "CWD"
            | "TEMP_DIR"
            | "TIMEOUT"
            | "LIFETIME_SECONDS"
            | "DOCKER_IMAGE"
            | "SSH_HOST"
            | "SSH_USER"
            | "SSH_PORT"
            | "SSH_SYNC_FILES"
            | "CONTAINER_CPU"
            | "CONTAINER_MEMORY"
            | "CONTAINER_DISK"
            | "CONTAINER_PERSISTENT"
            | "DOCKER_VOLUMES"
            | "DOCKER_MOUNT_CWD_TO_WORKSPACE"
            | "DOCKER_NETWORK"
            | "DOCKER_SHM_SIZE"
            | "DOCKER_RUN_AS_HOST_USER"
            | "DOCKER_SNAP_COMPAT"
            | "DOCKER_PERSIST_ACROSS_PROCESSES"
            | "DOCKER_SHARED_CONTAINER_KEY"
            | "DOCKER_ORPHAN_REAPER"
            | "SANDBOX_DIR"
            | "PERSISTENT_SHELL"
            | "HOME_MODE"
    )
}
fn apply(env: &mut Variables, mapping: &Value) {
    if let Some(fields) = mapping.as_object() {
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
    for (k, v) in dotenv.iter().chain(overlay) {
        if k.strip_prefix("TERMINAL_").is_some_and(allowed) {
            values.insert(k.clone(), v.clone());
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
    if backend.trim().is_empty()
        || (owner.is_some()
            && matches!(
                backend.trim().to_ascii_lowercase().as_str(),
                "local" | "ssh"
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
