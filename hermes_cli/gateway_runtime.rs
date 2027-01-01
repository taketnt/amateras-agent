//! Discover one verified owner and coordinate explicit local starts.
pub use super::gateway_runtime_attach::{Endpoint as GatewayEndpoint, GatewayDiscovery};
use super::{
    gateway_runtime_discovery::{
        missing_owner_state, query_identify, DiscoveryError, DiscoveryHost,
    },
    gateway_runtime_multiplex::{
        implied_host_root, multiplexer_root_for, multiplexer_serves_home, ProfilePolicy,
    },
    gateway_runtime_progress::{Observations, StartRunway},
    gateway_runtime_replace::{self as replace, Host as ReplaceHost},
    gateway_runtime_start::{spawn_unmanaged_gateway, LaunchHost},
    gateway_start_refusal::start_refusal_since,
};
use crate::gateway::{drain_control::RESTART_WAIT_REASON, runtime_ownership::canonical_home};
use serde_json::Value;
use std::{
    collections::BTreeSet,
    net::SocketAddr,
    path::{Path, PathBuf},
};

pub const DEFAULT_ENSURE_TIMEOUT: f64 = 60.0;

pub fn endpoint_payload(endpoint: &GatewayEndpoint) -> Value {
    endpoint.payload()
}
pub fn attachable(result: &GatewayDiscovery) -> bool {
    result.attachable()
}

pub(super) fn verdict(state: &str, reason: &str) -> GatewayDiscovery {
    GatewayDiscovery {
        state: state.into(),
        reason_code: reason.into(),
        ..Default::default()
    }
}

pub fn control_home_for<'a>(home: &'a Path, endpoint: Option<&'a GatewayEndpoint>) -> &'a Path {
    endpoint
        .and_then(|ep| ep.control_home.as_deref())
        .unwrap_or(home)
}

fn same_home(a: &Path, b: &Path) -> bool {
    let (Ok(a), Ok(b)) = (canonical_home(a), canonical_home(b)) else {
        return false;
    };
    if cfg!(windows) {
        a.to_str()
            .zip(b.to_str())
            .is_some_and(|(a, b)| a.eq_ignore_ascii_case(b))
    } else {
        a == b
    }
}

pub fn endpoint(payload: &Value, home: &Path, control: Option<&Path>) -> GatewayDiscovery {
    if payload["runtime_protocol"].as_u64() != Some(1) {
        return verdict("incompatible", "runtime_protocol");
    }
    let mut rows = payload["served_profiles"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|r| {
            r["home"]
                .as_str()
                .is_some_and(|s| Path::new(s).is_absolute() && same_home(Path::new(s), home))
        });
    let Some(profile) = rows
        .next()
        .and_then(|r| r["profile_id"].as_str())
        .filter(|s| !s.is_empty())
    else {
        return verdict("inaccessible", "profile_mismatch");
    };
    if rows.next().is_some() {
        return verdict("inaccessible", "profile_mismatch");
    }
    let state = payload["state"].as_str().unwrap_or_default();
    let restart = state == "draining" && payload["drain_reason"] == RESTART_WAIT_REASON;
    if matches!(state, "starting" | "draining" | "conflict") && !restart {
        let idle = state == "draining" && payload["drain_reason"] == "idle_exit";
        return verdict(state, if idle { "idle_exit" } else { "" });
    }
    if !restart && state != "ready" {
        return verdict("inaccessible", "invalid_runtime_state");
    }
    let caps = payload["capabilities"].as_array().and_then(|items| {
        items
            .iter()
            .map(|v| v.as_str().map(str::to_owned))
            .collect::<Option<BTreeSet<String>>>()
    });
    let Some(capabilities) = caps.filter(|c| c.contains("session-authority-v1")) else {
        return verdict("incompatible", "session_authority_unavailable");
    };
    let instance = payload["instance_id"].as_str().unwrap_or_default();
    let epoch = payload["authority_epoch"].as_u64().unwrap_or_default();
    if epoch == 0 || instance.is_empty() {
        return verdict("inaccessible", "invalid_runtime_identity");
    }
    let origin = payload["api_origin"].as_str().unwrap_or_default();
    if !origin.split_once("://").is_some_and(|(scheme, address)| {
        matches!(scheme, "http" | "https")
            && !address.contains('%')
            && address
                .parse::<SocketAddr>()
                .is_ok_and(|addr| addr.ip().is_loopback() && addr.port() != 0)
    }) {
        return verdict("inaccessible", "invalid_api_origin");
    }
    let supervisor = payload["supervisor"].as_str().unwrap_or_default();
    if !matches!(
        supervisor,
        "none" | "systemd" | "launchd" | "windows" | "external"
    ) {
        return verdict("inaccessible", "invalid_supervisor");
    }
    let mut result = verdict(state, if restart { RESTART_WAIT_REASON } else { "" });
    result.endpoint = Some(GatewayEndpoint {
        profile_id: profile.into(),
        instance_id: instance.into(),
        authority_epoch: epoch,
        runtime_protocol: 1,
        api_origin: origin.into(),
        supervisor: supervisor.into(),
        capabilities,
        control_home: control.map(Path::to_path_buf),
        code_sha: payload["code_sha"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
        sessions_only: payload["sessions_only"] == true,
    });
    result
}

pub trait RuntimeHost:
    DiscoveryHost + ProfilePolicy + Observations + ReplaceHost + LaunchHost
{
    /// Prove local profile access before any path probes or overlay traversal.
    fn permitted(&self, home: &Path) -> bool;
    fn runs_elsewhere(&self, home: &Path) -> bool;
    fn update_fenced(&self, home: &Path) -> bool;
    fn wall_clock(&self) -> f64;
    fn wait(&self, seconds: f64);
    fn child_exit(&self, pid: u32) -> Option<i32>;
    fn service_installed(&self, home: &Path) -> Result<bool, &'static str>;
    /// Refuse unless exact account, executable, profile, and permission have
    /// been established. The deadline uses the same monotonic clock as now().
    fn start_authorized_service(&self, home: &Path, deadline: f64) -> Result<(), &'static str>;
    fn replacement_authorized(&self, home: &Path) -> bool;
    fn overlay_verified(&self, _home: &Path, _owner: &Path) -> bool {
        false
    }
}

pub fn gateway_profile_home(host: &impl RuntimeHost, home: &Path) -> Result<PathBuf, &'static str> {
    if !host.permitted(home) || !home.is_absolute() {
        return Err("authorization");
    }
    let home = canonical_home(home).map_err(|_| "invalid_home")?;
    if !host.permitted(&home) {
        return Err("authorization");
    }
    let lock = home.join("gateway.lock");
    if cfg!(unix) && lock.is_symlink() {
        let target = lock.canonicalize().map_err(|_| "unsafe_control_path")?;
        let parent = target.parent().ok_or("unsafe_control_path")?;
        if !target.ends_with("gateway.lock")
            || !host.permitted(parent)
            || !host.overlay_verified(&home, parent)
        {
            return Err("unsafe_control_path");
        }
        return Ok(parent.into());
    }
    Ok(home)
}

fn failure(error: DiscoveryError) -> GatewayDiscovery {
    match error {
        DiscoveryError::Timeout => verdict("inaccessible", "control_timeout"),
        DiscoveryError::Refused(code) => verdict("inaccessible", code),
        DiscoveryError::Missing => verdict("absent", ""),
    }
}

fn observe(host: &impl RuntimeHost, home: &Path, timeout: f64) -> GatewayDiscovery {
    if host.runs_elsewhere(home) {
        return verdict("inaccessible", "profile_runs_elsewhere");
    }
    let start = host.now();
    match query_identify(host, home, timeout) {
        Ok(data) => return endpoint(&data, home, None),
        Err(DiscoveryError::Missing) => {}
        Err(e) => return failure(e),
    }
    if let Some(root) =
        multiplexer_root_for(home, host.default_root()).filter(|r| host.permitted(r))
    {
        match query_identify(host, &root, timeout - (host.now() - start)) {
            Ok(data) => {
                let result = endpoint(&data, home, Some(&root));
                if result.reason_code != "profile_mismatch" {
                    return result;
                }
                let name = home
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or_default();
                if data["parked_profiles"]
                    .as_object()
                    .is_some_and(|m| m.keys().any(|k| k.eq_ignore_ascii_case(name)))
                {
                    return verdict("inaccessible", "profile_parked");
                }
            }
            Err(DiscoveryError::Missing) => {}
            Err(e) => return failure(e),
        }
    }
    verdict(missing_owner_state(host, home), "")
}

pub fn discover_gateway_endpoint(
    host: &impl RuntimeHost,
    home: &Path,
    timeout: f64,
) -> GatewayDiscovery {
    if !timeout.is_finite() || timeout <= 0.0 {
        return verdict("inaccessible", "invalid_invocation");
    }
    match gateway_profile_home(host, home) {
        Ok(path) if !host.runs_elsewhere(home) => observe(host, &path, timeout),
        Ok(_) => verdict("inaccessible", "profile_runs_elsewhere"),
        Err(e) => verdict("inaccessible", e),
    }
}

pub fn ready_owner(host: &impl RuntimeHost, home: &Path, timeout: f64) -> Option<GatewayDiscovery> {
    let path = gateway_profile_home(host, home).ok()?;
    if host.update_fenced(&path) || host.update_fenced(host.default_root()) {
        return None;
    }
    let result = discover_gateway_endpoint(host, home, timeout);
    (result.state == "ready" && result.endpoint.as_ref().is_some_and(|e| !e.sessions_only))
        .then_some(result)
}

#[derive(Clone, Copy, Default)]
pub struct EnsureOptions {
    pub timeout: Option<f64>,
    pub idle_exit: bool,
    pub sessions_only: bool,
    pub replace_existing: bool,
}

pub fn ensure_gateway_runtime(
    host: &impl RuntimeHost,
    profile: &Path,
    opts: EnsureOptions,
) -> GatewayDiscovery {
    let mut runway = match StartRunway::new(opts.timeout, DEFAULT_ENSURE_TIMEOUT, host.now()) {
        Ok(v) => v,
        Err(_) => return verdict("inaccessible", "invalid_invocation"),
    };
    let home = match gateway_profile_home(host, profile) {
        Ok(path) => path,
        Err(e) => return verdict("inaccessible", e),
    };
    let mut requested: Option<PathBuf> = None;
    let mut child = None;
    let mut replaced = false;
    let mut since = host.wall_clock();
    let mut delay: f64 = 0.025;
    loop {
        let now = host.now();
        let deadline = runway.extend(now, requested.as_slice(), child, host);
        let budget = deadline - now;
        if !budget.is_finite() || budget <= 0.0 {
            return verdict("starting", "deadline");
        }
        if host.runs_elsewhere(profile) || host.runs_elsewhere(&home) {
            return verdict("inaccessible", "profile_runs_elsewhere");
        }
        let fenced = host.update_fenced(&home) || host.update_fenced(host.default_root());
        let observed = observe(host, &home, budget);
        if fenced {
            return if observed.state == "draining" && observed.attachable() {
                observed
            } else {
                verdict("draining", "update_paused")
            };
        }
        let mismatch =
            observed.state == "incompatible" && observed.reason_code == "runtime_protocol";
        let upgrade = !opts.idle_exit
            && !opts.sessions_only
            && observed.state == "ready"
            && observed.endpoint.as_ref().is_some_and(|e| e.sessions_only)
            && !host.has_live_work(control_home_for(&home, observed.endpoint.as_ref()));
        if (mismatch || upgrade)
            && opts.replace_existing
            && !replaced
            && host.replacement_authorized(&home)
        {
            replaced = true;
            match replace::replace_incompatible_owner(host, &home, deadline) {
                Ok(()) => {
                    requested = None;
                    child = None;
                    host.wait(0.1_f64.min(budget));
                    continue;
                }
                Err(e) if mismatch => {
                    let mut result = observed;
                    result.detail = replace::refusal_detail(e)
                        .unwrap_or("Owner replacement refused")
                        .into();
                    return result;
                }
                Err(_) => return observed,
            }
        }
        if observed.state == "draining"
            && matches!(observed.reason_code.as_str(), "idle_exit" | "replaced")
        {
            requested = None;
            child = None;
        } else if observed.reason_code == "control_timeout" {
            host.wait(delay.min(budget));
            continue;
        } else if observed.state == "starting" {
            requested.get_or_insert_with(|| home.clone());
        } else if observed.state == "absent" {
            if let Some(waiting) = &requested {
                if let Some(refusal) = start_refusal_since(waiting, since) {
                    let mut result = verdict("inaccessible", &refusal.reason_code);
                    result.detail = refusal.detail;
                    return result;
                }
                if child.and_then(|pid| host.child_exit(pid)).is_some() {
                    return verdict("inaccessible", "runtime_exited");
                }
            } else {
                let root = implied_host_root(&home, host);
                if let Some(r) = &root {
                    if !host.permitted(r) {
                        return verdict("inaccessible", "authorization");
                    }
                    match missing_owner_state(host, r) {
                        "starting" => {
                            requested = Some(r.clone());
                            continue;
                        }
                        "inaccessible" => return verdict("inaccessible", "authorization"),
                        _ => {}
                    }
                }
                let mut target =
                    multiplexer_serves_home(&home, host).unwrap_or_else(|| home.clone());
                if !host.permitted(&target) {
                    return verdict("inaccessible", "authorization");
                }
                let mut service = host.service_installed(&target);
                if service == Ok(false) && target == home {
                    if let Some(root) = root {
                        target = root;
                        service = host.service_installed(&target);
                    }
                }
                let installed = match service {
                    Ok(v) => v,
                    Err(e) => return verdict("inaccessible", e),
                };
                if observe(host, &home, deadline - host.now()).state != "absent" {
                    continue;
                }
                if host.update_fenced(&target)
                    || host.runs_elsewhere(&target)
                    || !host.permitted(&target)
                {
                    return verdict("inaccessible", "authorization");
                }
                since = host.wall_clock();
                if installed {
                    if let Err(e) = host.start_authorized_service(&target, deadline) {
                        return verdict("inaccessible", e);
                    }
                } else {
                    match spawn_unmanaged_gateway(
                        host,
                        &target,
                        deadline,
                        opts.idle_exit,
                        opts.sessions_only,
                        false,
                    ) {
                        Ok(pid) => child = Some(pid),
                        Err(e) => return verdict("inaccessible", e),
                    }
                }
                requested = Some(target);
            }
        } else {
            return observed;
        }
        host.wait(delay.min((deadline - host.now()).max(0.0)));
        delay = (delay * 1.5).min(0.05);
    }
}

crate::native::failure::named! {
    OverlayOutsideScope: ["Exception"],
}

crate::native::inputs::fields! {
    Payload {
        capabilities,
        code_sha,
        drain_reason,
        instance_id,
        parked_profiles,
        runtime_protocol,
        served_profiles,
        sessions_only,
        state,
        supervisor,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Record {
        start_time,
    }
}

crate::native::inputs::required! {
    Payload {
        runtime_protocol,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Work {
        active_agents_or_active_work ["active_agents", "active_work"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Payload {
        api_origin,
    }
    Work {
        active_agents,
        active_work,
    }
}

crate::native::inputs::checks! {
    Payload {
        drain_reason_is_idle_exit ["drain_reason"] eq => "idle_exit",
        sessions_only_is_true ["sessions_only"] eq => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn identity_requires_unique_profile_and_literal_loopback_origin() {
        let home = std::env::temp_dir().canonicalize().unwrap();
        let row = json!({"profile_id":"p","home":home});
        let mut data = json!({"runtime_protocol":1,"served_profiles":[row],"state":"ready",
            "capabilities":["session-authority-v1"],"instance_id":"i","authority_epoch":1,
            "supervisor":"none","api_origin":"http://[::1]:8000"});
        let public = crate::gateway::run_bootstrap::identify_runtime(
            &home,
            &json!({"kind":"amateras-gateway","instance_id":"i"}),
            &data,
        );
        assert!(endpoint(&public, &home, None).attachable());
        assert!(endpoint(&data, &home, None).attachable());
        data["api_origin"] = json!("http://localhost:8000");
        assert_eq!(
            endpoint(&data, &home, None).reason_code,
            "invalid_api_origin"
        );
        data["served_profiles"] = json!([row, row]);
        assert_eq!(endpoint(&data, &home, None).reason_code, "profile_mismatch");
    }
}
