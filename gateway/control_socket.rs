//! Local control protocol framing. The host owns peer authentication and the transport.
use super::{
    control_dispatch::ControlRequestDispatcher,
    control_resolve::{resolve_profile_handler, Resolver},
    run_sessions_only,
    session_authorities::served_profile_name,
    status,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    io,
    path::{Path, PathBuf},
    sync::{mpsc, Arc},
    time::Duration,
};
pub const CONTROL_PROTOCOL_VERSION: u64 = 1;
pub const MAX_REQUEST_BYTES: usize = 64 * 1024;
pub const MAX_RESPONSE_BYTES: usize = 512 * 1024;
pub const DEFAULT_CLIENT_TIMEOUT: Duration = Duration::from_secs(2);
pub const UPDATE_PAUSE_CLIENT_TIMEOUT: Duration = Duration::from_secs(7);
fn home_hash(home: &Path) -> io::Result<String> {
    let path = home.canonicalize()?;
    let text = path.to_str().ok_or(io::ErrorKind::InvalidInput)?;
    #[cfg(windows)]
    let text = text.to_lowercase();
    Ok(format!("{:x}", Sha256::digest(text.as_bytes()))[..16].to_string())
}
pub fn windows_pipe_name(home: &Path) -> io::Result<String> {
    Ok(format!(r"\\.\pipe\amateras-gateway-{}", home_hash(home)?))
}
#[cfg(unix)]
fn private_directory(path: &Path, uid: u32) -> bool {
    use std::os::unix::fs::MetadataExt;
    path.is_absolute()
        && path.canonicalize().ok().as_deref() == Some(path)
        && path
            .symlink_metadata()
            .is_ok_and(|m| m.is_dir() && m.uid() == uid && m.mode() & 0o077 == 0)
}
#[cfg(unix)]
fn private_socket(path: &Path, uid: u32) -> bool {
    use std::os::unix::fs::{FileTypeExt, MetadataExt};
    path.as_os_str().len() <= 100
        && path.parent().is_some_and(|p| private_directory(p, uid))
        && path
            .symlink_metadata()
            .is_ok_and(|m| m.file_type().is_socket() && m.uid() == uid && m.mode() & 0o077 == 0)
}
/// Resolve a candidate only. A fallback directory must be created privately,
/// checked again, and bound without unlinking any unverified existing entry.
#[cfg(unix)]
pub fn resolve_server_socket_path(
    home: &Path,
    uid: u32,
    runtime: Option<&Path>,
) -> io::Result<(PathBuf, Option<PathBuf>)> {
    if !private_directory(home, uid) {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let direct = home.join("gateway.sock");
    if direct.as_os_str().len() <= 100 {
        return Ok((direct, None));
    }
    let name = format!("amateras-gw-{}", home_hash(home)?);
    for root in runtime
        .filter(|dir| private_directory(dir, uid))
        .into_iter()
        .chain([Path::new("/tmp")])
    {
        let dir = root.join(&name);
        let path = dir.join("control.sock");
        if path.as_os_str().len() > 100 {
            continue;
        }
        if !private_directory(&dir, uid)
            && !dir
                .symlink_metadata()
                .is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
        {
            continue;
        }
        return Ok((path, Some(home.join("gateway.sock.path"))));
    }
    Err(io::ErrorKind::PermissionDenied.into())
}
#[cfg(unix)]
pub fn resolve_client_socket_path(home: &Path, uid: u32) -> Option<PathBuf> {
    use std::os::unix::fs::MetadataExt;
    if !private_directory(home, uid) {
        return None;
    }
    let direct = home.join("gateway.sock");
    if private_socket(&direct, uid) {
        return Some(direct);
    }
    let pointer = home.join("gateway.sock.path");
    let meta = pointer.symlink_metadata().ok()?;
    if !meta.is_file() || meta.uid() != uid || meta.mode() & 0o077 != 0 || meta.len() > 512 {
        return None;
    }
    let raw = std::fs::read_to_string(pointer).ok()?;
    let target = PathBuf::from(raw.trim_start_matches('\u{feff}').trim());
    let suffix = format!("amateras-gw-{}/control.sock", home_hash(home).ok()?);
    (target.ends_with(suffix) && private_socket(&target, uid)).then_some(target)
}
pub fn launch_supervisor(identity: &Value) -> Option<&str> {
    ["launch_supervisor", "supervisor"]
        .iter()
        .filter_map(|key| identity[*key].as_str())
        .find(|s| !s.is_empty() && *s != "none")
}
pub fn build_identify_payload(home: &Path, record: &Value, runtime: &Value) -> Value {
    let supervisor = launch_supervisor(record)
        .filter(|s| {
            matches!(
                *s,
                "systemd" | "launchd" | "windows" | "manual" | "desktop" | "external"
            )
        })
        .unwrap_or("manual");
    let kind = record["kind"].as_str().filter(|s| *s == "amateras-gateway");
    let started = record["start_time"]
        .as_u64()
        .filter(|n| *n > 0)
        .map(Value::from)
        .unwrap_or_else(|| json!(status::start_time(record)));
    let mut result = json!({"protocol":CONTROL_PROTOCOL_VERSION,"pid":std::process::id(),"kind":kind,
        "start_time":started,"amateras_home":home,"profile":served_profile_name(home),
        "supervisor":supervisor,"launch_supervisor":supervisor});
    for key in ["code_sha", "code_fingerprint"] {
        if let Some(v) = record[key]
            .as_str()
            .filter(|s| (7..=128).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            result[key] = v.into();
        }
    }
    if let Some(id) = record["instance_id"].as_str().filter(|s| {
        !s.is_empty()
            && s.len() <= 128
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
    }) {
        result["instance_id"] = id.into();
    }
    if let Some(pid) = record["listener_pid"]
        .as_u64()
        .filter(|n| *n > 0 && u32::try_from(*n).is_ok())
    {
        result["listener_pid"] = pid.into();
    }
    if let Some(rows) = runtime["served_profiles"]
        .as_array()
        .filter(|v| !v.is_empty())
    {
        let mut public = Vec::new();
        for row in rows {
            let Some(path) = row["home"].as_str().filter(|s| {
                Path::new(s).is_absolute() && s.len() <= 4096 && !s.chars().any(char::is_control)
            }) else {
                continue;
            };
            let Some(id) = row["profile_id"].as_str().filter(|s| {
                *s == path
                    || (!s.is_empty()
                        && s.len() <= 128
                        && s.bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b)))
            }) else {
                continue;
            };
            public.push(json!({"profile_id":id,"home":path}));
        }
        result["served_profiles"] = Value::Array(public);
    }
    if run_sessions_only::sessions_only_active() {
        result["sessions_only"] = json!(true)
    }
    result
}
pub fn build_status_payload(
    runtime: &Value,
    params: &Value,
    portal_fields: &Value,
) -> Result<Value, &'static str> {
    let portal = params
        .get("portal")
        .map_or(Some(false), Value::as_bool)
        .ok_or("portal must be a boolean")?;
    let mut result = runtime
        .as_object()
        .cloned()
        .map(Value::Object)
        .unwrap_or_else(|| json!({}));
    if portal {
        for key in [
            "active_agents",
            "updated_at",
            "gateway_exit_reason",
            "gateway_busy",
            "gateway_drainable",
            "restart_drain_timeout",
            "profiles",
            "peer_access",
            "gateway_platforms",
        ] {
            if let Some(v) = portal_fields.get(key) {
                result[key] = v.clone()
            }
        }
    }
    result["protocol"] = json!(CONTROL_PROTOCOL_VERSION);
    result["answering_pid"] = json!(std::process::id());
    result["answered_at"] = json!(crate::cron::jobs_time::now_epoch());
    if run_sessions_only::sessions_only_active() {
        result["sessions_only"] = json!(true)
    }
    Ok(result)
}
/// This value must originate at the authenticated transport, never the JSON request.
#[derive(Clone)]
pub struct PeerSubject {
    subject: String,
    home: PathBuf,
    pub login_uid: Option<u32>,
}
impl PeerSubject {
    pub fn subject(&self) -> &str {
        &self.subject
    }
    #[cfg(unix)]
    pub fn from_socket_credentials(
        home: &Path,
        owner_uid: u32,
        peer_uid: u32,
        login_uid: Option<u32>,
    ) -> Option<Self> {
        (owner_uid == peer_uid && private_directory(home, owner_uid)).then(|| Self {
            subject: format!("uid:{peer_uid}"),
            home: home.into(),
            login_uid,
        })
    }
}
pub trait ControlHost: Resolver {
    fn identity(&self) -> Value;
    /// Return public runtime data only, with secrets removed.
    fn public_status(&self) -> Value;
    fn portal_fields(&self) -> Value {
        json!({})
    }
    fn permitted(&self, peer: &PeerSubject, verb: &str, params: &Value) -> bool;
    fn handle(
        &self,
        _peer: &PeerSubject,
        _verb: &str,
        _params: &Value,
    ) -> Result<Value, &'static str> {
        Err("unknown verb")
    }
    /// A local host must bind the grant to this peer, instance, profile,
    /// purpose and scope. No ticket is available by default.
    fn mint_ticket(&self, _peer: &PeerSubject, _params: &Value) -> Result<String, &'static str> {
        Err("bootstrap unavailable")
    }
}
pub struct GatewayControlServer<H> {
    pub home: PathBuf,
    pub host: H,
}
fn encode(mut response: Value, id: Option<&Value>) -> Vec<u8> {
    response["protocol"] = json!(CONTROL_PROTOCOL_VERSION);
    if let Some(id) = id {
        response["id"] = id.clone()
    }
    let mut encoded = response.to_string();
    if encoded.len() > MAX_RESPONSE_BYTES {
        let mut short = json!({"ok":false,"error":"response_too_large","code":"response_too_large","limit":MAX_RESPONSE_BYTES,"protocol":CONTROL_PROTOCOL_VERSION});
        if let Some(id) = id {
            short["id"] = id.clone()
        }
        encoded = short.to_string();
    }
    encoded.push('\n');
    encoded.into_bytes()
}
impl<H: ControlHost> GatewayControlServer<H> {
    fn session_ticket(&self, peer: &PeerSubject, params: &Value) -> Result<Value, &'static str> {
        let invalid = "invalid bootstrap parameters";
        let object = params.as_object().ok_or(invalid)?;
        let identity = self.host.identity();
        let instance = identity["instance_id"]
            .as_str()
            .filter(|v| !v.is_empty())
            .ok_or("bootstrap unavailable")?;
        if object.keys().any(|k| {
            !matches!(
                k.as_str(),
                "profile_id"
                    | "instance_id"
                    | "purpose"
                    | "scope"
                    | "subject"
                    | "restart_wait"
                    | "via"
            )
        }) || params["instance_id"] != instance
            || params["profile_id"]
                .as_str()
                .is_none_or(|s| s.trim().is_empty())
            || params["purpose"]
                .as_str()
                .is_none_or(|s| s.trim().is_empty())
            || params.get("scope").is_some_and(|s| {
                s != "profile" && !(s == "host" && params["purpose"] == "interactive")
            })
            || params.get("restart_wait").is_some_and(|v| v != "refuse")
            || params.get("via").is_some_and(|v| v != "dashboard-login")
            || params.get("subject").is_some_and(|v| v != peer.subject())
        {
            return Err(invalid);
        }
        let ticket = self.host.mint_ticket(peer, params)?;
        if ticket.is_empty() {
            return Err("bootstrap unavailable");
        }
        Ok(
            json!({"ticket":ticket,"expires_in_seconds":30,"instance_id":instance,"profile_id":params["profile_id"],"runtime_protocol":1}),
        )
    }
    fn process(&self, request: &Value, peer: &PeerSubject) -> Result<Value, &'static str> {
        let verb = request["verb"]
            .as_str()
            .filter(|v| !v.is_empty())
            .ok_or("invalid verb")?;
        let empty = json!({});
        let params = request.get("params").unwrap_or(&empty);
        if !params.is_object() || peer.home != self.home || !self.host.permitted(peer, verb, params)
        {
            return Err("permission denied");
        }
        match verb {
            "identify" => Ok(super::run_bootstrap::identify_runtime(
                &self.home,
                &self.host.identity(),
                &self.host.public_status(),
            )),
            "status" => build_status_payload(
                &self.host.public_status(),
                params,
                &if params["portal"] == true {
                    self.host.portal_fields()
                } else {
                    Value::Null
                },
            ),
            "resolve-profile" => resolve_profile_handler(&self.host, request, &self.home),
            "session-ticket" => self.session_ticket(peer, params),
            _ if request.get("params").is_none() => Err("private parameters required"),
            _ => self.host.handle(peer, verb, params),
        }
    }
    pub fn handle_request_line(&self, raw: &[u8], peer: Option<&PeerSubject>) -> Vec<u8> {
        let bad = || encode(json!({"ok":false,"error":"invalid control request"}), None);
        if raw.is_empty() || raw.len() > MAX_REQUEST_BYTES {
            return bad();
        }
        let Ok(request) = serde_json::from_slice::<Value>(raw) else {
            return bad();
        };
        let Some(object) = request.as_object() else {
            return bad();
        };
        let id = request.get("id");
        if object
            .keys()
            .any(|k| !matches!(k.as_str(), "protocol" | "verb" | "id" | "params"))
            || request["protocol"].as_u64() != Some(CONTROL_PROTOCOL_VERSION)
            || id.is_some_and(|v| {
                !(v.is_u64() || v.is_i64() || v.as_str().is_some_and(|s| s.chars().count() <= 128))
            })
        {
            return bad();
        }
        let response = match peer
            .ok_or("authenticated peer required")
            .and_then(|p| self.process(&request, p))
        {
            Ok(value) => json!({"ok":true,"result":value}),
            Err(e) => json!({"ok":false,"error":e}),
        };
        encode(response, id)
    }
    pub fn dispatch(
        self: Arc<Self>,
        dispatcher: &ControlRequestDispatcher,
        raw: Vec<u8>,
        peer: PeerSubject,
    ) -> io::Result<mpsc::Receiver<Vec<u8>>>
    where
        H: Send + Sync + 'static,
    {
        if raw.len() > MAX_REQUEST_BYTES {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        dispatcher.dispatch(raw, Some(peer.subject.clone()), move |data, _| {
            self.handle_request_line(data, Some(&peer))
        })
    }
}
/// The injected exchange checks the server identity before transmitting.
pub fn query_gateway_control_response(
    verb: &str,
    params: &Value,
    timeout: Duration,
    exchange: impl FnOnce(&[u8], Duration) -> io::Result<Option<Vec<u8>>>,
) -> (Option<Value>, bool, Option<String>) {
    if !params.is_object() || verb.is_empty() {
        return (None, false, Some("invalid control request".into()));
    }
    let mut request =
        json!({"protocol":CONTROL_PROTOCOL_VERSION,"verb":verb,"id":1,"params":params}).to_string();
    request.push('\n');
    if request.len() > MAX_REQUEST_BYTES {
        return (None, false, Some("request too large".into()));
    }
    let raw = match exchange(request.as_bytes(), timeout) {
        Ok(Some(v)) => v,
        Ok(None) => return (None, false, None),
        Err(_) => return (None, true, None),
    };
    let malformed = || {
        (
            None,
            true,
            Some("malformed gateway control response".to_owned()),
        )
    };
    if raw.len() > MAX_RESPONSE_BYTES + 1 {
        return malformed();
    }
    let Ok(response) = serde_json::from_slice::<Value>(&raw) else {
        return malformed();
    };
    if response["protocol"].as_u64() != Some(CONTROL_PROTOCOL_VERSION)
        || response["id"].as_u64() != Some(1)
    {
        return malformed();
    }
    if response["ok"] == true && response["result"].is_object() {
        return (Some(response["result"].clone()), true, None);
    }
    if response["ok"] != false {
        return malformed();
    }
    (
        None,
        true,
        response["error"]
            .as_str()
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(str::to_owned),
    )
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new("XDG_RUNTIME_DIR", InputType::Text, None)]
};

pub const MAX_UNIX_PATH: usize = 100;
pub const UPDATE_PAUSE_HANDLER_WAIT_SECONDS: f64 = 5.0;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Params {
        portal => false,
        restart_wait => "refuse",
        scope => "profile",
        via,
    }
    Runtime {
        active_agents => 0,
        exit_reason,
        gateway_state,
        platforms,
        updated_at,
    }
}

crate::native::inputs::required! {
    Params {
        instance_id,
        profile_id,
        purpose,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Params {
        restart_wait ["restart_wait"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Request {
        id,
        params,
        protocol,
        verb,
    }
    Response {
        error,
        ok,
        result,
    }
    Topology {
        profile_platforms || {},
    }
}

crate::native::inputs::assign! {
    Params {
        set_force ["force"] => true,
        set_only_if_draining ["only_if_draining"] => true,
    }
    Payload {
        set_params ["params"],
        set_served_profiles ["served_profiles"],
    }
    Response {
        set_id ["id"],
    }
    TooLarge {
        set_id ["id"],
    }
}

crate::native::inputs::checks! {
    Response {
        ok_is_true ["ok"] eq => true,
    }
}
