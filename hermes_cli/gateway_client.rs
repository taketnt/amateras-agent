//! JSON-RPC framing over a caller-authorized, already bound gateway transport.

use crate::contracts::{
    base::{Checked, Request, Spec, PROTOCOL},
    canonical::RuntimeDescribe,
    config_free_tier_control::{Preference, PreferenceValue},
    profiles_vault_complete_foreign_subagents::{
        CompletePath, CompleteSlash, CompleteSlashResult, CompletionItem, CompletionItemsResult,
    },
    projects_pets::wire as projects,
    registry::{self, Kind},
};
use std::{
    net::{SocketAddr, TcpStream, ToSocketAddrs},
    sync::{
        atomic::{AtomicUsize, Ordering},
        mpsc, Arc,
    },
    time::{Duration, Instant},
};
use tungstenite::{
    client::IntoClientRequest, client_tls_with_config, protocol::WebSocketConfig, Message,
};

use serde_json::{json, Value};
use std::collections::VecDeque;

pub const DEFAULT_RPC_TIMEOUT: u64 = 30;
pub const COMPRESS_RPC_TIMEOUT: u64 = 660;
pub const DEFAULT_MAX_FRAME_BYTES: usize = 8 << 20;
pub const EVENT_OVERFLOW_FRAMES: usize = 16384;
pub const EVENT_OVERFLOW_BYTES: usize = 8 << 20;

#[derive(Debug, PartialEq)]
pub enum Failure {
    NotSent,
    Disconnected,
    Timeout,
    Refusal {
        reason: String,
        code: Option<i64>,
        data: Value,
    },
}

impl Failure {
    pub fn reason(&self) -> &str {
        match self {
            Self::NotSent => "not_sent",
            Self::Disconnected => "disconnected_outcome_unknown",
            Self::Timeout => "timeout_outcome_unknown",
            Self::Refusal { reason, .. } => reason,
        }
    }

    pub fn unknown_method(&self) -> bool {
        matches!(
            self,
            Self::Refusal {
                code: Some(-32601),
                ..
            }
        ) || self.reason() == "unknown_method"
    }
}

pub fn rpc_error(error: &Value) -> Failure {
    fn scalar(v: &Value) -> bool {
        v.is_null()
            || v.is_boolean()
            || v.is_i64()
            || v.is_u64()
            || v.as_str()
                .is_some_and(|s| s.chars().count() <= 200 && !s.contains(char::is_control))
    }
    let mut data = json!({});
    if let Some(fields) = error["data"].as_object() {
        for (k, v) in fields {
            if data.as_object().unwrap().len() == 16 {
                break;
            }
            if k.chars().count() <= 64
                && !k.contains(char::is_control)
                && (scalar(v)
                    || v.as_array()
                        .is_some_and(|a| a.len() <= 16 && a.iter().all(scalar)))
            {
                data[k] = v.clone();
            }
        }
    }
    let reason = [error["message"].as_str(), data["reason"].as_str()]
        .into_iter()
        .flatten()
        .find(|s| {
            s.chars().count() <= 80
                && s.chars().any(char::is_alphanumeric)
                && s.chars().all(|c| c == '_' || c.is_alphanumeric())
        })
        .unwrap_or("request_failed")
        .to_owned();
    Failure::Refusal {
        reason,
        code: error["code"].as_i64(),
        data,
    }
}

/// Host enforces a single deadline across all frames, pins the owner and session,
/// and obtains human authorization before sending each exact request.
pub trait Transport {
    fn authorize(&self, method: &str, params: &Value) -> bool;
    fn request_id(&mut self) -> String;
    fn exchange(
        &mut self,
        request: &Value,
        timeout: u64,
        receive: &mut dyn FnMut(&[u8]) -> Result<bool, Failure>,
    ) -> Result<(), Failure>;
}

/// Implementations pin a validated owner and advance the epoch on every replacement.
pub trait BoundTransport: Transport {
    fn owner_epoch(&self) -> u64;
}

fn completion_input(sid: &str, token: &str, max: usize) -> bool {
    !sid.trim().is_empty()
        && !sid.chars().any(char::is_control)
        && !token.is_empty()
        && token.len() <= max
        && !token.chars().any(char::is_control)
}
fn valid_items(items: &[CompletionItem]) -> bool {
    items.iter().all(|row| {
        !row.text.is_empty()
            && [&row.text, &row.display, &row.meta]
                .iter()
                .all(|s| !s.chars().any(char::is_control))
    })
}
fn invalid_completion() -> Failure {
    rpc_error(&json!({"message":"invalid_gateway_result"}))
}

/// Presentation fields from the gateway's redacted client configuration.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct DisplaySettings {
    pub timestamps: Option<bool>,
    pub paste_lines: Option<usize>,
    pub paste_chars: Option<usize>,
}

impl DisplaySettings {
    fn parse(result: &Value) -> Result<Self, Failure> {
        fn limit(value: &Value) -> Option<usize> {
            if let Some(text) = value.as_str() {
                return text.trim().parse().ok();
            }
            let n = value.as_f64()?;
            (n >= 0.0 && n < usize::MAX as f64).then(|| n.round() as usize)
        }
        let config = &result["config"];
        if !config.is_object() {
            return Err(rpc_error(&json!({"message":"invalid_gateway_result"})));
        }
        Ok(Self {
            timestamps: config["display"]["timestamps"].as_bool(),
            paste_lines: limit(&config["paste_collapse_threshold"]),
            paste_chars: limit(&config["paste_collapse_char_threshold"]),
        })
    }
}

pub struct GatewayClient<T> {
    pub transport: T,
    sequence: u64,
    events: VecDeque<(Value, usize)>,
    bytes: usize,
    pub reply_surface_supported: bool,
    pub observe_computer_supported: bool,
}

pub fn sensitive(v: &Value) -> bool {
    match v {
        Value::Array(a) => a.iter().any(sensitive),
        Value::Object(m) => m.iter().any(|(k, v)| {
            let key = k.to_ascii_lowercase().replace(['-', '_'], "");
            matches!(
                key.as_str(),
                "apikey"
                    | "clientenv"
                    | "env"
                    | "headers"
                    | "authorization"
                    | "cookie"
                    | "password"
                    | "credentials"
                    | "token"
                    | "accesstoken"
                    | "secret"
                    | "refreshtoken"
                    | "ticket"
                    | "baseurl"
            ) || sensitive(v)
        }),
        _ => false,
    }
}

impl<T: Transport> GatewayClient<T> {
    pub fn new(transport: T) -> Self {
        Self {
            transport,
            sequence: 0,
            events: VecDeque::new(),
            bytes: 0,
            reply_surface_supported: false,
            observe_computer_supported: false,
        }
    }

    /// Fetch only for the named session. Never retry at profile scope.
    pub fn display_settings(&mut self, session: &str) -> Result<DisplaySettings, Failure> {
        let params = json!({"key":"full", "session_id":session});
        if !display_read("config.get", &params) {
            return Err(Failure::NotSent);
        }
        let response = self.call_checked("config.get", params, Some(5))?;
        DisplaySettings::parse(&response)
    }

    fn project_query<R: Spec>(&mut self, method: &str, p: Value) -> Result<Checked<R>, Failure> {
        if !project_read(method, &p) {
            return Err(Failure::NotSent);
        }
        let result = self.call(method, p, Some(10))?;
        Checked::parse(result).map_err(|_| rpc_error(&json!({"message":"invalid_gateway_result"})))
    }
    pub fn projects(&mut self) -> Result<Checked<projects::ProjectsPayload>, Failure> {
        self.project_query("projects.list", json!({}))
    }
    pub fn project(&mut self, id: &str) -> Result<Checked<projects::ProjectResult>, Failure> {
        self.project_query("projects.get", json!({"id":id}))
    }
    pub fn project_for_cwd(
        &mut self,
        cwd: Option<&str>,
    ) -> Result<Checked<projects::ProjectsForCwdResult>, Failure> {
        self.project_query(
            "projects.for_cwd",
            cwd.map_or_else(|| json!({}), |cwd| json!({"cwd":cwd})),
        )
    }
    pub fn project_tree(
        &mut self,
        limit: u16,
        pinned: &[String],
    ) -> Result<Checked<projects::ProjectsTreeResult>, Failure> {
        self.project_query(
            "projects.tree",
            json!({"per_project_limit":limit,"pinned_ids":pinned}),
        )
    }
    pub fn project_sessions(
        &mut self,
        id: &str,
        limit: u16,
        cursor: Option<&str>,
        pinned: &[String],
    ) -> Result<Checked<projects::ProjectsProjectSessionsResult>, Failure> {
        let mut params = json!({"project_id":id,"limit":limit,"pinned_ids":pinned});
        if let Some(cursor) = cursor {
            params["cursor"] = json!(cursor);
        }
        let result: Checked<projects::ProjectsProjectSessionsResult> =
            self.project_query("projects.project_sessions", params)?;
        let project = &result.value()["project"];
        if !project.is_null() && project["id"] != id {
            return Err(rpc_error(&json!({"message":"invalid_gateway_result"})));
        }
        Ok(result)
    }
    /// A terminal can read the host inventory. Scans and replacement of
    /// cached rows remain explicit host operations.
    pub fn discovered_repos(
        &mut self,
    ) -> Result<Checked<projects::ProjectsDiscoverReposResult>, Failure> {
        self.project_query("projects.discover_repos", json!({"scan":false}))
    }

    /// A missing session targets the profile bound at negotiation. Never
    /// retry a refused session request as a profile request.
    pub fn preference(
        &mut self,
        session: Option<&str>,
        key: Preference,
    ) -> Result<PreferenceValue, Failure> {
        self.preference_rpc(session, key, None)
    }
    pub fn set_preference(
        &mut self,
        session: Option<&str>,
        key: Preference,
        value: Value,
    ) -> Result<PreferenceValue, Failure> {
        self.preference_rpc(session, key, Some(value))
    }
    fn preference_rpc(
        &mut self,
        session: Option<&str>,
        key: Preference,
        value: Option<Value>,
    ) -> Result<PreferenceValue, Failure> {
        let mut p = json!({"key":key.key()});
        if let Some(sid) = session {
            p["session_id"] = json!(sid);
        }
        let write = value.is_some();
        let method = if let Some(v) = value {
            p["value"] = v;
            "config.set"
        } else {
            "config.get"
        };
        if !preference_request(method, &p) {
            return Err(Failure::NotSent);
        }
        let result = self.call_checked(method, p, Some(5))?;
        key.decode(&result, write)
            .ok_or_else(|| rpc_error(&json!({"message":"invalid_gateway_result"})))
    }

    /// Complete only the slash token, never an unrelated draft or instruction.
    pub fn complete_slash(
        &mut self,
        session_id: &str,
        text: &str,
    ) -> Result<CompleteSlashResult, Failure> {
        if !text.starts_with('/') || !completion_input(session_id, text, 8192) {
            return Err(Failure::NotSent);
        }
        let value = self.call_checked(
            CompleteSlash::METHOD,
            serde_json::to_value(CompleteSlash { session_id, text })
                .map_err(|_| Failure::NotSent)?,
            Some(3),
        )?;
        let result: CompleteSlashResult =
            serde_json::from_value(value).map_err(|_| invalid_completion())?;
        if result
            .replace_from
            .is_some_and(|pos| pos > text.chars().count())
            || !valid_items(&result.items)
        {
            return Err(invalid_completion());
        }
        Ok(result)
    }

    pub fn complete_path(
        &mut self,
        session_id: &str,
        word: &str,
    ) -> Result<CompletionItemsResult, Failure> {
        if !completion_input(session_id, word, 4096) {
            return Err(Failure::NotSent);
        }
        let value = self.call_checked(
            CompletePath::METHOD,
            serde_json::to_value(CompletePath { session_id, word })
                .map_err(|_| Failure::NotSent)?,
            Some(3),
        )?;
        let result: CompletionItemsResult =
            serde_json::from_value(value).map_err(|_| invalid_completion())?;
        if !valid_items(&result.items) {
            return Err(invalid_completion());
        }
        Ok(result)
    }
    pub fn pop_event(&mut self) -> Option<Value> {
        let (v, size) = self.events.pop_front()?;
        self.bytes -= size;
        Some(v)
    }

    pub fn receive_event(&mut self, frame: Value) -> Result<(), Failure> {
        let size = frame.to_string().len();
        if size > DEFAULT_MAX_FRAME_BYTES
            || self.bytes + size > EVENT_OVERFLOW_BYTES
            || self.events.len() >= EVENT_OVERFLOW_FRAMES
        {
            return Err(Failure::Disconnected);
        }
        if frame["method"] == "event" && frame["params"]["type"] == "gateway.ready" {
            let p = &frame["params"]["payload"];
            self.reply_surface_supported = p["reply_surface"] == true;
            self.observe_computer_supported = p["observe_computer"] == true;
        }
        self.events.push_back((frame, size));
        self.bytes += size;
        Ok(())
    }

    /// Validate both directions for dynamically selected methods. Never retry
    /// an invalid reply: the remote operation might already have completed.
    pub fn call_checked(
        &mut self,
        method: &str,
        params: Value,
        timeout: Option<u64>,
    ) -> Result<Value, Failure> {
        let spec = registry::v1(method).ok_or(Failure::NotSent)?;
        spec.check_input(&params).map_err(|_| Failure::NotSent)?;
        let value = self.call(method, params, timeout)?;
        spec.check_output(&value)
            .map_err(|_| rpc_error(&json!({"message":"invalid_gateway_result"})))?;
        Ok(value)
    }

    pub fn call(
        &mut self,
        method: &str,
        params: Value,
        timeout: Option<u64>,
    ) -> Result<Value, Failure> {
        if !params.is_object() || sensitive(&params) || !self.transport.authorize(method, &params) {
            return Err(Failure::NotSent);
        }
        self.sequence = self.sequence.checked_add(1).ok_or(Failure::NotSent)?;
        let id = self.sequence;
        let req = json!({"jsonrpc":"2.0","method":method,"params":params,"id":id});
        if req.to_string().len() > DEFAULT_MAX_FRAME_BYTES {
            return Err(Failure::NotSent);
        }
        let mut answer = None;
        let mut held = Vec::new();
        let mut bytes = self.bytes;
        let available = EVENT_OVERFLOW_FRAMES - self.events.len();
        let result =
            self.transport
                .exchange(&req, timeout.unwrap_or(DEFAULT_RPC_TIMEOUT), &mut |raw| {
                    if raw.len() > DEFAULT_MAX_FRAME_BYTES {
                        return Err(Failure::Disconnected);
                    }
                    let frame: Value =
                        serde_json::from_slice(raw).map_err(|_| Failure::Disconnected)?;
                    if frame.get("method").is_none() && frame["id"] == id {
                        answer = Some(match frame.get("error") {
                            Some(e) => Err(rpc_error(e)),
                            None => frame.get("result").cloned().ok_or(Failure::Disconnected),
                        });
                        return Ok(true);
                    }
                    if frame["method"].is_string() {
                        bytes += raw.len();
                        if bytes > EVENT_OVERFLOW_BYTES || held.len() >= available {
                            return Err(Failure::Disconnected);
                        }
                        held.push(frame);
                    }
                    Ok(false)
                });
        for event in held {
            self.receive_event(event)?;
        }
        result?;
        answer.unwrap_or(Err(Failure::Disconnected))
    }
}

/// One WebSocket per owner. No HTTP proxy, redirect, or automatic retransmission.
pub struct Socket {
    loopback: bool,
    incoming: mpsc::Receiver<String>,
    outgoing: mpsc::SyncSender<WriteRequest>,
    queued: Arc<AtomicUsize>,
    owner: Option<Value>,
    next: u64,
    negotiated: bool,
}
struct WriteRequest {
    text: String,
    sent: mpsc::Sender<()>,
}
impl Socket {
    /// Whether the connected address is on the loopback interface.
    pub fn is_loopback(&self) -> bool {
        self.loopback
    }
    /// An explicit URL gets neither a local ticket nor a fallback to local discovery.
    pub fn explicit(url: &str) -> Result<Self, Failure> {
        Self::open(url, None)
    }
    pub(crate) fn open(url: &str, ticket: Option<&str>) -> Result<Self, Failure> {
        let mut req = url.into_client_request().map_err(|_| Failure::NotSent)?;
        let uri = req.uri();
        let port = match uri.scheme_str() {
            Some("ws") => 80,
            Some("wss") => 443,
            _ => return Err(Failure::NotSent),
        };
        let authority = uri
            .authority()
            .filter(|a| !a.as_str().contains('@'))
            .ok_or(Failure::NotSent)?;
        let host = authority.host().trim_matches(['[', ']']);
        let address = if let Some(t) = ticket {
            let addr = url
                .strip_prefix("ws://")
                .and_then(|s| s.strip_suffix("/api/ws"))
                .and_then(|s| s.parse().ok())
                .filter(|a: &SocketAddr| a.ip().is_loopback())
                .ok_or(Failure::NotSent)?;
            req.headers_mut().insert(
                "Sec-WebSocket-Protocol",
                format!("{PROTOCOL}, {t}")
                    .parse()
                    .map_err(|_| Failure::NotSent)?,
            );
            addr
        } else {
            (host, authority.port_u16().unwrap_or(port))
                .to_socket_addrs()
                .map_err(|_| Failure::NotSent)?
                .next()
                .ok_or(Failure::NotSent)?
        };
        let timeout = Duration::from_secs(10);
        let tcp = TcpStream::connect_timeout(&address, timeout).map_err(|_| Failure::NotSent)?;
        tcp.set_read_timeout(Some(timeout))
            .and_then(|_| tcp.set_write_timeout(Some(timeout)))
            .map_err(|_| Failure::NotSent)?;
        let control = tcp.try_clone().map_err(|_| Failure::NotSent)?;
        let config = WebSocketConfig::default()
            .max_message_size(Some(DEFAULT_MAX_FRAME_BYTES))
            .max_frame_size(Some(DEFAULT_MAX_FRAME_BYTES));
        let (mut stream, res) =
            client_tls_with_config(req, tcp, Some(config), None).map_err(|_| Failure::NotSent)?;
        if ticket.is_some()
            && res
                .headers()
                .get("Sec-WebSocket-Protocol")
                .map(|h| h.as_bytes())
                != Some(PROTOCOL.as_bytes())
        {
            return Err(Failure::NotSent);
        }
        control
            .set_read_timeout(Some(Duration::from_millis(20)))
            .map_err(|_| Failure::NotSent)?;
        let (outgoing, writes) = mpsc::sync_channel::<WriteRequest>(1);
        let (events, incoming) = mpsc::sync_channel(EVENT_OVERFLOW_FRAMES);
        let queued = Arc::new(AtomicUsize::new(0));
        let bytes = queued.clone();
        // Keep reading while the terminal is idle. A full queue closes this connection
        // rather than discarding a prompt or retaining an unbounded transcript.
        std::thread::Builder::new()
            .name("gateway-ws".into())
            .spawn(move || loop {
                match writes.try_recv() {
                    Ok(w) => {
                        if stream.send(Message::text(w.text)).is_err() {
                            break;
                        }
                        let _ = w.sent.send(());
                    }
                    Err(mpsc::TryRecvError::Disconnected) => {
                        let _ = stream.close(None);
                        break;
                    }
                    Err(mpsc::TryRecvError::Empty) => {}
                }
                match stream.read() {
                    Ok(Message::Text(t)) => {
                        if bytes.fetch_add(t.len(), Ordering::Relaxed) + t.len()
                            > EVENT_OVERFLOW_BYTES
                            || events.try_send(t.to_string()).is_err()
                        {
                            break;
                        }
                    }
                    Ok(Message::Ping(_)) => {
                        if stream.flush().is_err() {
                            break;
                        }
                    }
                    Ok(Message::Pong(_)) => (),
                    Err(tungstenite::Error::Io(e))
                        if matches!(
                            e.kind(),
                            std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                        ) => {}
                    _ => break,
                }
            })
            .map_err(|_| Failure::NotSent)?;
        Ok(Self {
            incoming,
            outgoing,
            queued,
            owner: None,
            next: 0,
            negotiated: false,
            loopback: address.ip().is_loopback(),
        })
    }
    pub(crate) fn bind(mut self, owner: &Value) -> Self {
        self.owner = Some(json!([
            owner["instance_id"],
            owner["profile_id"],
            owner["authority_epoch"]
        ]));
        self
    }
    fn read_until(&mut self, deadline: Instant) -> Result<Option<String>, Failure> {
        match self
            .incoming
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
        {
            Ok(raw) => {
                self.queued.fetch_sub(raw.len(), Ordering::Relaxed);
                Ok(Some(raw))
            }
            Err(mpsc::RecvTimeoutError::Timeout) => Ok(None),
            Err(mpsc::RecvTimeoutError::Disconnected) => Err(Failure::Disconnected),
        }
    }
    fn send(&mut self, v: &Value) -> Result<(), Failure> {
        let text = v.to_string();
        if text.len() > DEFAULT_MAX_FRAME_BYTES {
            return Err(Failure::NotSent);
        }
        let (sent, ack) = mpsc::channel();
        self.outgoing
            .send(WriteRequest { text, sent })
            .map_err(|_| Failure::NotSent)?;
        ack.recv().map_err(|_| Failure::Disconnected)
    }
}
fn model_selection(params: &Value) -> bool {
    params["operation"] == "model"
        && params["expected_generation"].is_u64()
        && params["expected_revision"].is_u64()
        && params["payload"]["model"]
            .as_str()
            .is_some_and(|s| !s.trim().is_empty())
        && params["payload"].as_object().is_some_and(|p| {
            p.iter()
                .all(|(k, v)| matches!(k.as_str(), "model" | "provider") && v.is_string())
        })
}

fn conversation_edit(params: &Value) -> bool {
    let Some(payload) = params["payload"].as_object() else {
        return false;
    };
    if !params["expected_generation"].is_u64()
        || !params["expected_revision"].is_u64()
        || payload.len() > 1
    {
        return false;
    }
    match params["operation"].as_str() {
        Some("rewind") => params["payload"]["target_message_id"].is_u64(),
        Some("delete") => payload.is_empty(),
        Some("branch") => payload.is_empty() || params["payload"]["title"].is_string(),
        Some("compress") => payload.is_empty() || params["payload"]["focus"].is_string(),
        _ => false,
    }
}

#[test]
fn conversation_changes_require_revision_and_known_fields() {
    let mut p = json!({"operation":"rewind","payload":{"target_message_id":7},"expected_revision":1,"expected_generation":2});
    assert!(conversation_edit(&p));
    p["payload"]["extra"] = json!(true);
    assert!(!conversation_edit(&p));
    p["payload"] = json!({});
    p["operation"] = json!("delete");
    assert!(conversation_edit(&p));
    p["expected_revision"] = Value::Null;
    assert!(!conversation_edit(&p));
}

const COMMAND_METHODS: &[&str] = &[
    "config.show",
    "image.attach_bytes",
    "session.export",
    "session.worktrees",
    "session.control.read",
    "rollback.list",
    "rollback.diff",
    "rollback.restore",
    "session.steer",
    "prompt.btw",
    "prompt.background",
    "subagent.list",
    "subagent.interrupt",
    "subagent.steer",
    "subagent.tail",
    "commands.catalog",
    CompleteSlash::METHOD,
    CompletePath::METHOD,
    "slash.exec",
    "skills.manage",
    "plugins.manage",
    "tools.list",
    "tools.configure",
    "mcp.servers.list",
    "reload.env",
    "reload.mcp",
    "browser.manage",
    "connectors.catalog",
    "connectors.connect",
    "connectors.accounts",
    "connectors.accounts.remove",
    "connectors.operation.status",
];

#[test]
fn command_methods_have_contracts() {
    for method in COMMAND_METHODS {
        assert!(registry::v1(method).is_some(), "{method}");
    }
    assert!(!COMMAND_METHODS.contains(&"mcp.servers.set_api_key"));
    assert!(COMMAND_METHODS.contains(&"session.control.read"));
    assert!(!COMMAND_METHODS.contains(&"session.control"));
}

fn project_read(method: &str, p: &Value) -> bool {
    if p.get("profile").is_some() || !p.is_object() {
        return false;
    }
    let valid = |v: &Value| {
        v.as_str().is_some_and(|s| {
            !s.trim().is_empty() && s.len() <= 4096 && !s.chars().any(char::is_control)
        })
    };
    match method {
        "projects.list" => true,
        "projects.get" => valid(&p["id"]),
        "projects.for_cwd" => p.get("cwd").is_none_or(valid),
        "projects.discover_repos" => p.get("scan").is_none_or(|s| s == false),
        "projects.tree" | "projects.project_sessions" => {
            (method == "projects.tree" || valid(&p["project_id"]))
                && p.get("cursor").is_none_or(valid)
                && ["limit", "per_project_limit", "preview_limit"]
                    .iter()
                    .all(|k| {
                        p.get(*k)
                            .is_none_or(|v| matches!(v.as_u64(), Some(1..=200)))
                    })
                && p.get("session_limit")
                    .is_none_or(|v| matches!(v.as_u64(), Some(1..=5000)))
                && p.get("pinned_ids").is_none_or(|v| {
                    v.as_array()
                        .is_some_and(|a| a.len() <= 500 && a.iter().all(valid))
                })
        }
        _ => false,
    }
}

fn display_read(method: &str, p: &Value) -> bool {
    method == "config.get"
        && p.as_object().is_some_and(|fields| fields.len() == 2)
        && p["key"] == "full"
        && p["session_id"].as_str().is_some_and(|s| {
            !s.trim().is_empty() && s.len() <= 512 && !s.chars().any(char::is_control)
        })
}

#[test]
fn display_read_requires_exact_session_and_read_method() {
    let request = json!({"session_id":"s","key":"full"});
    assert!(display_read("config.get", &request));
    assert!(!display_read("config.set", &request));
    for invalid in [
        json!({"key":"full"}),
        json!({"key":"full","session_id":" "}),
        json!({"key":"full","session_id":"s\n"}),
        json!({"key":"full","session_id":"s".repeat(513)}),
        json!({"key":"full","session_id":"s","profile":"other"}),
        json!({"key":"full","session_id":"s","cwd":"other"}),
        json!({"key":"other","session_id":"s"}),
    ] {
        assert!(!display_read("config.get", &invalid));
    }
}

#[test]
fn display_settings_extract_only_typed_presentation_fields() {
    let response = json!({"config":{
        "display":{"timestamps":false}, "paste_collapse_threshold":"0",
        "paste_collapse_char_threshold":10.6, "unrelated":"ignored"
    }});
    assert_eq!(
        DisplaySettings::parse(&response).unwrap(),
        DisplaySettings {
            timestamps: Some(false),
            paste_lines: Some(0),
            paste_chars: Some(11)
        }
    );
    let invalid = json!({"config":{"display":{"timestamps":"yes"},
        "paste_collapse_threshold":-1,"paste_collapse_char_threshold":"bad"}});
    assert_eq!(
        DisplaySettings::parse(&invalid).unwrap(),
        DisplaySettings::default()
    );
    assert!(DisplaySettings::parse(&json!({"config":null})).is_err());
}

fn preference_request(method: &str, p: &Value) -> bool {
    if !matches!(method, "config.get" | "config.set") {
        return false;
    }
    let Some(key) = p["key"].as_str().and_then(Preference::lookup) else {
        return false;
    };
    if p.get("session_id").is_some_and(|v| {
        v.as_str()
            .is_none_or(|s| s.trim().is_empty() || s.len() > 512 || s.chars().any(char::is_control))
    }) {
        return false;
    }
    let count = 1 + usize::from(p.get("session_id").is_some());
    let Some(fields) = p.as_object() else {
        return false;
    };
    if method == "config.get" {
        fields.len() == count
    } else {
        fields.len() == count + 1 && key.accepts(&p["value"])
    }
}
#[test]
fn only_named_profile_settings_are_allowed() {
    assert!(preference_request("config.get", &json!({"key":"skin"})));
    assert!(preference_request(
        "config.set",
        &json!({"key":"skin","value":"slate"})
    ));
    for p in [
        json!({"key":"skin","value":"../test"}),
        json!({"key":"skin","value":"slate","profile":"other"}),
        json!({"key":"yolo","value":"on"}),
        json!({"key":"theme","value":"red"}),
        json!({"key":"mouse","value":"off","session_id":null}),
        json!({"key":"density","value":"toggle","scope":"global"}),
        json!({"key":"indicator","value":"ascii","session_id":" "}),
        json!({"key":"details_mode.tools.foo","value":"hidden"}),
        json!({"key":"battery","value":{"on":true}}),
    ] {
        assert!(!preference_request("config.set", &p));
    }
}
impl Transport for Socket {
    fn authorize(&self, method: &str, params: &Value) -> bool {
        if registry::v1(method).is_none_or(|contract| contract.check_input(params).is_err()) {
            return false;
        }
        if COMMAND_METHODS.contains(&method)
            || display_read(method, params)
            || preference_request(method, params)
            || project_read(method, params)
        {
            return self.negotiated;
        }
        if method == "session.mutate" {
            return self.negotiated && (model_selection(params) || conversation_edit(params));
        }
        method == "runtime.describe"
            || (self.negotiated
                && matches!(
                    method,
                    "session.create"
                        | "prompt.submit"
                        | "prompt.cancel"
                        | "prompt.resolve_unknown"
                        | "session.transcript"
                        | "approval.respond"
                        | "clarify.respond"
                        | "session.interrupt"
                        | "session.resume"
                        | "session.events.since"
                        | "session.list"
                        | "model.options"
                        | "client.activity"
                        | "client.capabilities"
                        | "client.hello"
                ))
    }
    fn request_id(&mut self) -> String {
        self.next += 1;
        format!(
            "{}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos(),
            self.next
        )
    }
    fn exchange(
        &mut self,
        request: &Value,
        timeout: u64,
        receive: &mut dyn FnMut(&[u8]) -> Result<bool, Failure>,
    ) -> Result<(), Failure> {
        let end = Instant::now()
            .checked_add(Duration::from_secs(timeout))
            .ok_or(Failure::NotSent)?;
        self.send(request)?;
        loop {
            let raw = self.read_until(end)?.ok_or(Failure::Timeout)?;
            if receive(raw.as_bytes())? {
                return Ok(());
            }
        }
    }
}
impl GatewayClient<Socket> {
    pub fn receive(&mut self, timeout: Duration) -> Result<Option<Value>, Failure> {
        if let Some(frame) = self.pop_event() {
            return Ok(Some(frame));
        }
        let deadline = Instant::now()
            .checked_add(timeout)
            .ok_or(Failure::NotSent)?;
        while let Some(raw) = self.transport.read_until(deadline)? {
            let v: Value = serde_json::from_str(&raw).map_err(|_| Failure::Disconnected)?;
            if v["method"].is_string() {
                self.receive_event(v)?;
                return Ok(self.pop_event());
            }
        }
        Ok(None)
    }
    pub fn request<T: Request>(&mut self, request: &T) -> Result<Value, Failure> {
        self.call(
            T::METHOD,
            serde_json::to_value(request).map_err(|_| Failure::NotSent)?,
            None,
        )
    }
    /// Opt into strict output checks when both peers use this contract revision.
    /// A rejected result is not a signal to retry a potentially completed action.
    pub fn request_checked<T: Request>(&mut self, request: &T) -> Result<Value, Failure> {
        let contract = registry::v1(T::METHOD).ok_or(Failure::NotSent)?;
        let result = self.request(request)?;
        contract
            .check_output(&result)
            .map_err(|_| rpc_error(&json!({"message":"invalid_gateway_result"})))?;
        Ok(result)
    }

    /// Send only a result matching the declared server request. A missing
    /// handler must answer -32601 instead of leaving a remote prompt pending.
    pub fn answer(&mut self, request: &Value, answer: Option<Value>) -> Result<(), Failure> {
        let id = &request["id"];
        let method = request["method"].as_str().ok_or(Failure::NotSent)?;
        if !self.transport.negotiated || !(id.is_string() || id.is_number()) {
            return Err(Failure::NotSent);
        }
        let Some(result) = answer else {
            return self.transport.send(&json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":"Method not found"}}));
        };
        let contract = registry::lookup(Kind::ServerRequest, method).ok_or(Failure::NotSent)?;
        contract
            .check_input(&request["params"])
            .and_then(|_| contract.check_output(&result))
            .map_err(|_| Failure::NotSent)?;
        self.reply(id, result)
    }

    pub fn reply(&mut self, id: &Value, result: Value) -> Result<(), Failure> {
        if !self.transport.negotiated || !(id.is_string() || id.is_number()) {
            return Err(Failure::NotSent);
        }
        self.transport
            .send(&json!({"jsonrpc":"2.0","id":id,"result":result}))
    }
    pub fn negotiate(&mut self) -> Result<RuntimeDescribe, Failure> {
        let ready = self
            .receive(Duration::from_secs(10))?
            .ok_or(Failure::Timeout)?;
        if ready["method"] != "event"
            || ready["params"]["type"] != "gateway.ready"
            || ready["params"]["payload"]["session_authority"] != true
        {
            return Err(rpc_error(&json!({"message":"session_authority_required"})));
        }
        let info: RuntimeDescribe =
            serde_json::from_value(self.call("runtime.describe", json!({}), None)?)
                .map_err(|_| Failure::Disconnected)?;
        if self
            .transport
            .owner
            .as_ref()
            .is_some_and(|o| *o != json!([info.instance_id, info.profile_id, info.authority_epoch]))
        {
            return Err(rpc_error(&json!({"message":"owner_mismatch"})));
        }
        if !info.supports_tui() {
            return Err(rpc_error(&json!({"message":"unsupported_tui"})));
        }
        self.transport.negotiated = true;
        Ok(info)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_fenced_model_selections_are_allowed() {
        let mut params = json!({"operation":"model","expected_generation":1,"expected_revision":2,"payload":{"model":"m","provider":"p"}});
        assert!(model_selection(&params));
        params["operation"] = json!("delete");
        assert!(!model_selection(&params));
        params["operation"] = json!("model");
        params["payload"]["confirm"] = json!("yes");
        assert!(!model_selection(&params));
        params["payload"] = json!({"model":"m"});
        params["expected_generation"] = Value::Null;
        assert!(!model_selection(&params));
    }

    #[test]
    fn bounded_refusals_and_sensitive_fields() {
        let err = rpc_error(&json!({"message":"remote text","code":-32601,
            "data":{"reason":"unsupported_command","raw":{"nested":true}}}));
        assert_eq!(err.reason(), "unsupported_command");
        assert!(err.unknown_method());
        assert!(sensitive(&json!({"policy":{"api_key":"excluded"}})));
        assert!(!sensitive(&json!({"session_id":"a","text":"hello"})));
    }

    fn peer(authority: bool) -> (Socket, std::thread::JoinHandle<()>) {
        use tungstenite::handshake::server::{Request as Upgrade, Response};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("ws://{}/api/ws", listener.local_addr().unwrap());
        let handle = std::thread::spawn(move || {
            let (tcp, _) = listener.accept().unwrap();
            tcp.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
            let mut ws = tungstenite::accept_hdr(tcp, |req: &Upgrade, mut res: Response| {
                assert_eq!(
                    req.headers()["sec-websocket-protocol"],
                    "hermes-gateway-v1, hermes-gateway-ticket.fixture"
                );
                res.headers_mut()
                    .insert("sec-websocket-protocol", PROTOCOL.parse().unwrap());
                Ok(res)
            })
            .unwrap();
            let frame = |v: Value| Message::text(v.to_string());
            ws.send(frame(json!({"method":"event","params":{"type":"gateway.ready","payload":{"session_authority":authority}}}))).unwrap();
            if !authority {
                return;
            }
            let call: Value = serde_json::from_str(ws.read().unwrap().to_text().unwrap()).unwrap();
            assert_eq!(call["method"], "runtime.describe");
            ws.send(frame(
                json!({"id":call["id"],"method":"approval","params":{"session_id":"s"}}),
            ))
            .unwrap();
            ws.send(frame(json!({"id":call["id"],"result":{"instance_id":"i","profile_id":"p","authority_epoch":7,
                "capabilities":["durable-admission-v1","local-cli-create-v1"],"session_create":{"sources":["tui"],"parameters":[]}}}))).unwrap();
            let _=ws.send(frame(json!({"method":"event","params":{"type":"message.delta","payload":{"text":"受信"}}})));
        });
        (
            Socket::open(&url, Some("hermes-gateway-ticket.fixture")).unwrap(),
            handle,
        )
    }

    #[test]
    fn server_request_sharing_rpc_id_and_idle_event_survive() {
        let (socket, handle) = peer(true);
        let mut client = GatewayClient::new(socket);
        assert_eq!(
            client.call("session.create", json!({}), None),
            Err(Failure::NotSent)
        );
        assert_eq!(client.negotiate().unwrap().authority_epoch, 7);
        assert_eq!(
            client.receive(Duration::ZERO).unwrap().unwrap()["method"],
            "approval"
        );
        assert_eq!(
            client.receive(Duration::from_secs(2)).unwrap().unwrap()["params"]["payload"]["text"],
            "受信"
        );
        handle.join().unwrap();
    }

    #[test]
    fn missing_authority_and_changed_owner_refuse_without_fallback() {
        for (authority, reason) in [
            (false, "session_authority_required"),
            (true, "owner_mismatch"),
        ] {
            let (socket, handle) = peer(authority);
            let mut client = GatewayClient::new(
                socket.bind(&json!({"instance_id":"other","profile_id":"p","authority_epoch":7})),
            );
            assert_eq!(client.negotiate().err().unwrap().reason(), reason);
            assert_eq!(
                client.call("prompt.submit", json!({}), None),
                Err(Failure::NotSent)
            );
            handle.join().unwrap();
        }
    }
    #[test]
    fn reject_nonlocal_and_credential_urls_before_dial() {
        for url in [
            "ws://192.0.2.1:80/api/ws",
            "ws://127.0.0.1:80/api/ws?ticket=x",
            "ws://user@127.0.0.1:80/api/ws",
        ] {
            assert!(matches!(
                Socket::open(url, Some("hermes-gateway-ticket.fixture")),
                Err(Failure::NotSent)
            ));
        }
    }
    #[test]
    fn explicit_url_never_sends_grant_and_reads_while_idle() {
        use tungstenite::handshake::server::{Request as Upgrade, Response};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("ws://{}/custom", listener.local_addr().unwrap());
        let (tx, rx) = mpsc::channel();
        let peer = std::thread::spawn(move || {
            let (tcp, _) = listener.accept().unwrap();
            tcp.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
            let mut ws = tungstenite::accept_hdr(tcp, |req: &Upgrade, res: Response| {
                assert_eq!(req.uri().path(), "/custom");
                assert!(!req.headers().contains_key("sec-websocket-protocol"));
                Ok(res)
            })
            .unwrap();
            ws.send(Message::Ping(vec![1].into())).unwrap();
            assert!(matches!(ws.read().unwrap(), Message::Pong(_)));
            tx.send(()).unwrap();
            let frame = |v: Value| Message::text(v.to_string());
            ws.send(frame(json!({"method":"event","params":{"type":"gateway.ready","payload":{"session_authority":true}}}))).unwrap();
            let call: Value = serde_json::from_str(ws.read().unwrap().to_text().unwrap()).unwrap();
            ws.send(frame(json!({"id":call["id"],"result":{"instance_id":"i","profile_id":"p","authority_epoch":7,
                "capabilities":["durable-admission-v1","local-cli-create-v1"],"session_create":{"sources":["tui"],"parameters":[]}}}))).unwrap();
            ws.send(frame(
                json!({"jsonrpc":"2.0","method":"clarify","id":"q","params":{"session_id":"s","questions":[{"qid":"token","question":"確認"}]}}),
            ))
            .unwrap();
            let answer: Value =
                serde_json::from_str(ws.read().unwrap().to_text().unwrap()).unwrap();
            assert_eq!(
                answer,
                json!({"jsonrpc":"2.0","id":"q","result":{"answers":{"token":"skip"}}})
            );
            ws.send(frame(
                json!({"jsonrpc":"2.0","method":"unknown","id":27,"params":{}}),
            ))
            .unwrap();
            let unknown: Value =
                serde_json::from_str(ws.read().unwrap().to_text().unwrap()).unwrap();
            assert_eq!(unknown["id"], 27);
            assert_eq!(unknown["error"]["code"], -32601);
        });
        let mut client = GatewayClient::new(Socket::explicit(&url).unwrap());
        rx.recv_timeout(Duration::from_secs(4)).unwrap();
        client.negotiate().unwrap();
        let incoming = client.receive(Duration::from_secs(2)).unwrap().unwrap();
        assert_eq!(
            client.answer(&incoming, Some(json!({"answers":{"token":42}}))),
            Err(Failure::NotSent)
        );
        client
            .answer(&incoming, Some(json!({"answers":{"token":"skip"}})))
            .unwrap();
        let unknown = client.receive(Duration::from_secs(2)).unwrap().unwrap();
        client.answer(&unknown, None).unwrap();
        peer.join().unwrap();
    }
}

#[test]
fn project_queries_are_read_only_and_bounded() {
    assert!(project_read("projects.list", &json!({})));
    assert!(project_read(
        "projects.tree",
        &json!({"per_project_limit":200,"pinned_ids":["日本語"]})
    ));
    for (m, p) in [
        ("projects.discover_repos", json!({"scan":true})),
        ("projects.delete", json!({"id":"p"})),
        ("projects.record_repos", json!({"repos":[]})),
        ("projects.tree", json!({"profile":"other"})),
        ("projects.tree", json!({"per_project_limit":201})),
        (
            "projects.project_sessions",
            json!({"project_id":"p","cursor":"\n"}),
        ),
        (
            "projects.project_sessions",
            json!({"project_id":"p","limit":0}),
        ),
        ("projects.get", json!({"id":" "})),
        ("projects.for_cwd", json!({"cwd":"path\0tail"})),
    ] {
        assert!(!project_read(m, &p));
    }
}
