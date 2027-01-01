//! Explicitly approved container requests. No Docker socket or subprocess
//! access is performed here. The embedding host owns the isolated runtime.
use super::{
    docker_mount_guard::{cwd_bind_refusal, host_cwd_mount_refusal, MountEntry},
    path_utils::sanitize_task_id_for_path,
    terminal_scope::TerminalScope,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

pub trait TerminalHost {
    /// Must consult an authenticated approver for this exact scope and request.
    fn approve(&mut self, scope: &TerminalScope, operation: &str, request: &Value) -> bool;
    /// Only named operations are supported. Do not inherit environment variables.
    fn dispatch(
        &mut self,
        scope: &TerminalScope,
        operation: &str,
        request: &Value,
    ) -> Result<Value, String>;
}
pub(crate) fn approved(
    host: &mut impl TerminalHost,
    scope: &TerminalScope,
    op: &str,
    params: &Value,
) -> Result<Value, String> {
    if !host.approve(scope, op, params) {
        return Err("Terminal operation denied".into());
    }
    host.dispatch(scope, op, params)
}
pub fn sanitize_label_value(value: &str) -> String {
    if value.is_empty() {
        return "unknown".into();
    }
    value
        .chars()
        .take(63)
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                c
            } else {
                '_'
            }
        })
        .collect()
}
pub fn container_identity(profile: &str, shared_key: &str) -> String {
    if shared_key.is_empty() {
        return sanitize_label_value(profile);
    }
    let hash = format!("{:x}", Sha256::digest(shared_key));
    format!(
        "{}-{}",
        sanitize_label_value(shared_key)
            .chars()
            .take(50)
            .collect::<String>(),
        &hash[..12]
    )
}
pub fn reuse_environment_fingerprint(image: &str, mounts: &[String], home: &Path) -> String {
    let doc = json!({"image":image,"mount_args":mounts,"amateras_home":home});
    format!("{:x}", Sha256::digest(doc.to_string()))[..24].into()
}
pub fn build_security_args() -> Vec<String> {
    [
        "--cap-drop",
        "ALL",
        "--security-opt",
        "no-new-privileges",
        "--tmpfs",
        "/run:rw,noexec,nosuid,size=64m",
        "--network=none",
        "--pids-limit",
        "2048",
        "--pull=never",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect()
}
pub fn resource_args(cpu: f64, memory_mb: u64, shm_mb: u64) -> Result<Vec<String>, String> {
    if !cpu.is_finite() || cpu < 0.0 {
        return Err("Invalid CPU limit".into());
    }
    let mut args = vec![];
    if cpu > 0.0 {
        args.extend(["--cpus".into(), cpu.to_string()]);
    }
    if memory_mb > 0 {
        args.extend(["--memory".into(), format!("{memory_mb}m")]);
    }
    if shm_mb > 0 {
        args.extend(["--shm-size".into(), format!("{shm_mb}m")]);
    }
    Ok(args)
}
fn valid_id(id: &str) -> bool {
    id.len() == 64 && id.bytes().all(|b| b.is_ascii_hexdigit())
}
pub struct DockerEnvironment {
    scope: TerminalScope,
    plan: Value,
    requested: Vec<MountEntry>,
    id: Option<String>,
}
impl DockerEnvironment {
    /// Require an existing local image and a non-root user. Hosted tasks
    /// must go through hosted_scope::create_hosted_environment instead.
    pub fn new(
        scope: &TerminalScope,
        uid: u32,
        gid: u32,
        workspace: Option<&Path>,
        homes: &[PathBuf],
        users: &[PathBuf],
    ) -> Result<Self, String> {
        if scope.owner().is_some()
            || scope.terminal_env("TERMINAL_ENV", "") != "docker"
            || uid == 0
            || gid == 0
        {
            return Err("Local non-root Docker scope required".into());
        }
        if scope.terminal_bool("TERMINAL_DOCKER_NETWORK", false)
            || !matches!(scope.terminal_env("TERMINAL_DOCKER_VOLUMES", ""), "" | "[]")
        {
            return Err("Only isolated networking and verified workspace mounts supported".into());
        }
        let image = scope.terminal_env("TERMINAL_DOCKER_IMAGE", "");
        if !super::remote_common::valid_image(image) {
            return Err("Invalid local image".into());
        }
        let task = scope
            .bound_terminal_task()
            .filter(|s| !s.is_empty())
            .ok_or("Task required")?;
        let mut args = build_security_args();
        args.extend(["--user".into(), format!("{uid}:{gid}")]);
        args.extend(resource_args(
            scope
                .terminal_env("TERMINAL_CONTAINER_CPU", "0")
                .parse()
                .map_err(|_| "Invalid CPU")?,
            scope
                .terminal_env("TERMINAL_CONTAINER_MEMORY", "0")
                .parse()
                .map_err(|_| "Invalid memory")?,
            0,
        )?);
        let mut requested = vec![];
        if let Some(path) = workspace {
            let mut homes = homes.to_vec();
            homes.push(scope.home().into());
            if let Some(reason) = host_cwd_mount_refusal(path, &homes, users) {
                return Err(reason.into());
            }
            let path = path.canonicalize().map_err(|e| e.to_string())?;
            let source = path.to_str().ok_or("Invalid host path")?;
            if source.contains([',', '"', '\n', '\r']) {
                return Err("Invalid host mount".into());
            }
            args.extend([
                "--mount".into(),
                format!("type=bind,src={source},dst=/workspace,readonly"),
            ]);
            requested.push(MountEntry {
                kind: "bind".into(),
                source: source.into(),
                destination: "/workspace".into(),
                writable: false,
            });
        }
        let fingerprint = reuse_environment_fingerprint(image, &args, scope.home());
        let mut labels = json!({"amateras-environment":fingerprint,"amateras-task":sanitize_task_id_for_path(task),"amateras-egress":"off"});
        if let Some((_, suffix)) = task.rsplit_once(":ws:") {
            if suffix.len() == 16 && suffix.bytes().all(|b| b.is_ascii_hexdigit()) {
                labels["amateras-workspace"] = json!(suffix)
            }
        }
        Ok(Self {
            scope: scope.clone(),
            plan: json!({"image":image,"args":args,"labels":labels}),
            requested,
            id: None,
        })
    }
    fn inspect(&self, host: &mut impl TerminalHost, id: &str) -> Result<(), String> {
        if !valid_id(id) {
            return Err("Invalid container id".into());
        }
        let info = approved(host, &self.scope, "docker.inspect", &json!({"id":id}))?;
        let labels = &info["Config"]["Labels"];
        if info["Id"] != id
            || info["State"]["Running"] != true
            || info["HostConfig"]["NetworkMode"] != "none"
            || info["HostConfig"]["Privileged"] != false
            || super::docker_ownership::runs_as_root(&info)
            || super::docker_ownership::may_set_file_caps(&info)
            || !self.plan["labels"]
                .as_object()
                .is_some_and(|o| o.iter().all(|(k, v)| &labels[k] == v))
        {
            return Err("Container identity or isolation mismatch".into());
        }
        if let Some(reason) = cwd_bind_refusal(&info["Mounts"].to_string(), &self.requested) {
            return Err(reason.into());
        }
        Ok(())
    }
    pub fn attach_existing_container(
        &mut self,
        host: &mut impl TerminalHost,
        id: &str,
    ) -> Result<(), String> {
        if self.id.is_some() {
            return Err("Already attached".into());
        }
        self.inspect(host, id)?;
        self.id = Some(id.into());
        Ok(())
    }
    pub fn start_container(&mut self, host: &mut impl TerminalHost) -> Result<(), String> {
        if self.id.is_some() {
            return Err("Already attached".into());
        }
        let reply = approved(host, &self.scope, "docker.start", &self.plan)?;
        let id = reply["id"]
            .as_str()
            .filter(|s| valid_id(s))
            .ok_or("Missing container id")?;
        self.id = Some(id.into());
        self.inspect(host, id)
    }
    pub fn execute(
        &self,
        host: &mut impl TerminalHost,
        argv: &[String],
        timeout: u32,
    ) -> Result<Value, String> {
        let id = self.id.as_deref().ok_or("Container not running")?;
        if argv.is_empty() || argv.iter().any(|s| s.contains('\0')) {
            return Err("Invalid command".into());
        }
        self.inspect(host, id)?;
        approved(
            host,
            &self.scope,
            "docker.exec",
            &json!({"id":id,"argv":argv,"timeout_s":timeout.clamp(1,86400)}),
        )
    }
    pub fn cleanup(&mut self, host: &mut impl TerminalHost) -> Result<(), String> {
        if let Some(id) = &self.id {
            let reply = approved(
                host,
                &self.scope,
                "docker.remove",
                &json!({"id":id,"labels":self.plan["labels"]}),
            )?;
            if reply["removed"] != true {
                return Err("Container removal not confirmed".into());
            }
            self.id = None;
        }
        Ok(())
    }
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new("AMATERAS_DOCKER_BINARY", InputType::Text, None)]
};

pub const ORDERED_HOST_CWD_FALLBACK_MOUNTS: &[&str] = &["/host-cwd", "/host-cwd-2", "/host-cwd-3"];

pub fn matches_s6_init_entrypoints(value: &str) -> bool {
    matches!(value, "/init" | "/package/admin/s6-overlay/command/init")
}

pub const ORDERED_DOCKER_SEARCH_PATHS: &[&str] = &[
    "/usr/local/bin/docker",
    "/opt/homebrew/bin/docker",
    "/Applications/Docker.app/Contents/Resources/bin/docker",
];

pub const ORDERED_NETWORK_FLAGS: &[&str] = &["--network", "--net"];

crate::native::patterns::compiled!(WORKSPACE_TASK_PATTERN, r#":ws:([0-9a-f]{16})$"#);

crate::native::patterns::compiled!(LABEL_VALUE_OK_PATTERN, r#"[^A-Za-z0-9_.-]"#);

crate::native::patterns::compiled!(
    VOLUME_SPEC_PATTERN,
    r#"^(?P<host>.+):(?P<container>/[^:]+)(?::(?P<mode>[^:]*))?$"#
);

crate::native::inputs::fields! {
    @module result_inputs;
    Result {
        output => "",
        returncode => 0,
    }
}

pub const REUSE_CANDIDATE_LIMIT: usize = 5;

crate::native::inputs::required! {
    Entry {
        container_path,
        host_path,
    }
}
