//! Loopback HTTP adapter. One authenticated local operator per process.
use super::api_server_runs::{Failure, Runs};
use serde_json::{json, Value};
use std::{
    io::Cursor,
    sync::{Arc, Mutex},
};
use tiny_http::{Method, Request, Response, Server};

/// Preserve the earliest summaries, then fill the budget from the end.
/// Return messages in their original order even for a merged summary.
pub fn auto_truncate_response_history(history: &mut Vec<Value>, limit: usize) {
    if limit == 0 || history.len() <= limit {
        return;
    }
    let mut keep = vec![false; history.len()];
    let mut left = limit;
    for (index, row) in history.iter().enumerate() {
        if crate::agent::compaction::ui::display::is_compaction_summary_message(row) {
            keep[index] = true;
            left -= 1;
            if left == 0 {
                break;
            }
        }
    }
    for slot in keep.iter_mut().rev() {
        if left == 0 {
            break;
        }
        if !*slot {
            *slot = true;
            left -= 1;
        }
    }
    let mut flags = keep.into_iter();
    history.retain(|_| flags.next().unwrap_or(false));
}
pub const RESPONSES_AUTO_TRUNCATION_HISTORY_LIMIT: usize = 100;

pub fn project_client_message(message: &Value) -> Value {
    let fields = wire_inputs::Message(message);
    if fields.display_kind() == "hidden"
        && fields.display_metadata()["notification_category"] == "diagnostic"
    {
        let mut out = json!({"content":""});
        for key in [
            "id",
            "session_id",
            "role",
            "timestamp",
            "display_kind",
            "platform_message_id",
        ] {
            if let Some(v) = message.get(key) {
                out[key] = v.clone();
            }
        }
        return out;
    }
    crate::agent::compaction::ui::display::project_compaction_message_for_display(message)
        .unwrap_or_else(|| {
            let mut out = message.as_object().cloned().unwrap_or_default();
            for key in crate::session_rules::turns::ORDERED_COMPACTION_INTERNAL_FIELDS {
                out.remove(*key);
            }
            out.remove("_compressed_summary");
            out.insert("content".into(), json!(""));
            out.insert("display_kind".into(), json!("hidden"));
            Value::Object(out)
        })
}

type Reply = tiny_http::ResponseBox;
fn json_reply(code: u16, data: Value) -> Reply {
    Response::from_string(data.to_string())
        .with_status_code(code)
        .boxed()
        .with_header(
            "Content-Type: application/json"
                .parse::<tiny_http::Header>()
                .unwrap(),
        )
}
fn header<'a>(req: &'a Request, name: &'static str) -> Result<Option<&'a str>, Failure> {
    let mut h = req.headers().iter().filter(|h| h.field.equiv(name));
    let value = h.next().map(|h| h.value.as_str());
    if h.next().is_some() {
        return Err((400, "duplicate_header"));
    }
    Ok(value)
}
pub(super) const SESSION_KEY_HEADER: &str = "X-Hermes-Session-Key";

/// Read once after bearer authentication. Bind both the response header
/// and the replay identity to the same normalized key.
pub(super) struct AdmissionHeaders {
    pub(super) idempotency: Option<String>,
    pub(super) session: String,
}
impl AdmissionHeaders {
    fn parse(req: &Request) -> Result<Self, Failure> {
        let idempotency = header(req, "Idempotency-Key")?.map(str::to_owned);
        let session = header(req, SESSION_KEY_HEADER)?.unwrap_or_default().trim();
        if session.len() > 256 || session.bytes().any(|b| b.is_ascii_control()) {
            return Err((400, "invalid_session_key"));
        }
        Ok(Self {
            idempotency,
            session: session.to_owned(),
        })
    }
    fn apply(&self, reply: &mut Reply, replayed: bool) {
        if !self.session.is_empty() {
            // tiny_http supplies ASCII headers and parse rejects controls.
            reply.add_header(
                tiny_http::Header::from_bytes(SESSION_KEY_HEADER, self.session.as_str())
                    .expect("validated session key"),
            );
        }
        if replayed {
            reply.add_header(
                "Idempotency-Replayed: true"
                    .parse::<tiny_http::Header>()
                    .unwrap(),
            );
        }
    }
}
fn authenticated(req: &Request, secret: &str) -> bool {
    let Ok(Some(value)) = header(req, "Authorization") else {
        return false;
    };
    let Some((scheme, token)) = value.split_once(' ') else {
        return false;
    };
    if !scheme.eq_ignore_ascii_case("Bearer") || token.len() != secret.len() {
        return false;
    }
    token
        .bytes()
        .zip(secret.bytes())
        .fold(0u8, |acc, (a, b)| acc | std::hint::black_box(a ^ b))
        == 0
}
fn read_json(req: &mut Request) -> Result<Value, Failure> {
    read_json_limited(req, 65536)
}
fn read_json_limited(req: &mut Request, limit: usize) -> Result<Value, Failure> {
    // Check the declared size before waiting for the sender. Chunked
    // requests are subject to the same limit on actual decoded bytes.
    let len = header(req, "Content-Length")?.map(str::to_owned);
    let bytes =
        crate::gateway::run_api::read_bounded_http_body(req.as_reader(), len.as_deref(), limit)
            .map_err(|error| match error.kind() {
                std::io::ErrorKind::InvalidData => (413, "input_too_large"),
                _ => (400, "invalid_body"),
            })?;
    serde_json::from_slice(&bytes).map_err(|_| (400, "invalid_json"))
}
/// One waiting completion per server. Keep the remaining workers available for
/// approval replies even while an HTTP client is reading a long-lived SSE body.
struct WaitSlot;
static WAITING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
impl WaitSlot {
    fn acquire() -> Result<Self, Failure> {
        WAITING
            .compare_exchange(
                false,
                true,
                std::sync::atomic::Ordering::Acquire,
                std::sync::atomic::Ordering::Relaxed,
            )
            .map(|_| Self)
            .map_err(|_| (429, "run_busy"))
    }
}
impl Drop for WaitSlot {
    fn drop(&mut self) {
        WAITING.store(false, std::sync::atomic::Ordering::Release)
    }
}

// Bound long-lived responses separately from completions. At least one of
// the four HTTP workers must remain available to receive approval or stop.
static SUBSCRIBERS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
struct Subscription;
impl Subscription {
    fn acquire() -> Result<Self, Failure> {
        use std::sync::atomic::Ordering;
        SUBSCRIBERS
            .fetch_update(Ordering::Acquire, Ordering::Relaxed, |n| {
                (n < 2).then_some(n + 1)
            })
            .map(|_| Self)
            .map_err(|_| (429, "too_many_subscribers"))
    }
}
impl Drop for Subscription {
    fn drop(&mut self) {
        SUBSCRIBERS.fetch_sub(1, std::sync::atomic::Ordering::Release);
    }
}
fn request_version_supports_stream(req: &Request) -> bool {
    req.http_version() == &tiny_http::HTTPVersion(1, 1)
}
struct RunEvents {
    _slot: Subscription,
    run: Arc<super::api_server_runs::Run>,
    cursor: i64,
    supplied: bool,
    first: bool,
    pending: Cursor<Vec<u8>>,
    finished: bool,
}
impl RunEvents {
    fn open(
        run: Arc<super::api_server_runs::Run>,
        cursor: i64,
        supplied: bool,
    ) -> Result<Reply, Failure> {
        let body = Self {
            _slot: Subscription::acquire()?,
            run,
            cursor,
            supplied,
            first: true,
            pending: Cursor::new(b": open\n\n".to_vec()),
            finished: false,
        };
        Ok(Response::new(
            tiny_http::StatusCode(200),
            vec![
                "Content-Type: text/event-stream; charset=utf-8"
                    .parse()
                    .unwrap(),
                "X-Accel-Buffering: no".parse().unwrap(),
            ],
            body,
            None,
            None,
        )
        .with_chunked_threshold(1)
        .boxed())
    }
    fn frame(&mut self) -> String {
        use super::api_server_runs::StreamItem;
        match self
            .run
            .stream_item(self.cursor, std::time::Duration::from_secs(10))
        {
            StreamItem::KeepAlive => ": keepalive\n\n".into(),
            StreamItem::Closed => {
                self.finished = true;
                ": stream closed\n\n".into()
            }
            StreamItem::Event(event) => {
                let seq = event["seq"].as_i64().unwrap_or(0);
                let mut frame = String::new();
                if seq > self.cursor.saturating_add(1) {
                    if !self.first {
                        self.finished = true;
                        return ": stream closed\n\n".into();
                    }
                    let mut gap = json!({"event":"replay.truncated","run_id":event["run_id"],"oldest_retained_seq":seq,"timestamp":super::api_server_runs::now()});
                    if self.supplied {
                        gap["requested_seq"] = self.cursor.into();
                    }
                    frame = format!("data: {gap}\n\n");
                }
                self.first = false;
                self.cursor = seq;
                frame.push_str(&format!("id: {seq}\ndata: {event}\n\n"));
                frame
            }
        }
    }
}
impl std::io::Read for RunEvents {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        if out.is_empty() {
            return Ok(0);
        }
        let n = self.pending.read(out)?;
        if n != 0 || self.finished {
            return Ok(n);
        }
        self.pending = Cursor::new(self.frame().into_bytes());
        self.pending.read(out)
    }
}

struct CompletionBody {
    response_cursor: Option<usize>,
    cursor: i64,
    progress: Option<super::api_server_openai_routes::ChatToolProgress>,
    _slot: WaitSlot,
    run: Arc<super::api_server_runs::Run>,
    options: super::api_server_openai_routes::CompletionRequest,
    pending: Cursor<Vec<u8>>,
    finished: bool,
}
impl std::io::Read for CompletionBody {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        if out.is_empty() {
            return Ok(0);
        }
        loop {
            let n = self.pending.read(out)?;
            if n != 0 || self.finished {
                return Ok(n);
            }
            let timeout = std::time::Duration::from_secs(10);
            let update = if let Some(cursor) = self.response_cursor.as_mut() {
                Some(self.run.response_update(cursor, timeout))
            } else if self.progress.is_some() {
                Some(self.run.chat_update(&mut self.cursor, timeout))
            } else {
                None
            };
            let state = if let Some(update) = update {
                use super::api_server_runs::ChatUpdate;
                match update {
                    ChatUpdate::Tool(event) => {
                        let wire = if let Some(progress) = self.progress.as_mut() {
                            progress.frame(&event)
                        } else {
                            Some(
                                super::api_server_openai_routes::sse_frame(&event)
                                    .map_err(std::io::Error::other)?,
                            )
                        };
                        if let Some(wire) = wire {
                            self.pending = Cursor::new(wire.into_bytes());
                        }
                        continue;
                    }
                    ChatUpdate::KeepAlive => {
                        self.pending = Cursor::new(
                            super::api_server_openai_routes::SSE_KEEPALIVE
                                .as_bytes()
                                .to_vec(),
                        );
                        continue;
                    }
                    ChatUpdate::Settled(state) => state,
                }
            } else {
                self.run.wait_for_change(timeout)
            };
            let data = if matches!(state["status"].as_str(), Some("running" | "stopping")) {
                super::api_server_openai_routes::SSE_KEEPALIVE.to_owned()
            } else {
                self.finished = true;
                self.options
                    .terminal_after(&state, self.response_cursor.unwrap_or_default())
                    .map_err(std::io::Error::other)?
            };
            self.pending = Cursor::new(data.into_bytes());
        }
    }
}

fn bound_input(
    req: &mut Request,
    chat: bool,
) -> Result<(Value, super::api_server_runs::TranscriptBinding), Failure> {
    let mut body = read_json_limited(req, MAX_REQUEST_BYTES)?;
    let binding = super::api_server_runs::TranscriptBinding::parse(
        &mut body,
        header(req, "X-Hermes-Session-Id")?,
        chat,
    )?;
    Ok((body, binding))
}
fn transcript_header(reply: &mut Reply, binding: &super::api_server_runs::TranscriptBinding) {
    if let Some(id) = binding.id() {
        let mut encoded = String::new();
        for b in id.bytes() {
            if b.is_ascii_graphic() {
                encoded.push(b as char)
            } else {
                use std::fmt::Write;
                write!(encoded, "%{b:02X}").unwrap();
            }
        }
        if let Ok(h) = tiny_http::Header::from_bytes("X-Hermes-Session-Id", encoded.as_bytes()) {
            reply.add_header(h);
        }
    }
}
fn completion(
    req: &mut Request,
    runs: &Mutex<Runs>,
    chat: bool,
    settings: &ListenerSettings,
) -> Result<Reply, Failure> {
    use super::api_server_openai_routes::CompletionRequest;
    let headers = AdmissionHeaders::parse(req)?;
    let (body, binding) = bound_input(req, chat)?;
    let options = CompletionRequest::parse_local(&body, chat, false, settings.audio)
        .map_err(|reason| (400, reason))?;
    let slot = WaitSlot::acquire()?;
    let actor = crate::gateway::approval_actor::Actor::local_operator();
    let (run, replayed) = {
        let mut runs = runs.lock().unwrap();
        let (receipt, replayed) = runs.admit_completion(&options, &headers, &actor, &binding)?;
        (
            runs.find(receipt["run_id"].as_str().ok_or((500, "invalid_receipt"))?)?,
            replayed,
        )
    };
    let mut reply = if options.stream {
        let start = options
            .initial_frames(&run.snapshot())
            .map_err(|_| (500, "invalid_run"))?;
        // Replays describe a committed answer, not a new tool invocation.
        let progress = chat && !replayed && settings.progress;
        let reader = CompletionBody {
            response_cursor: (!chat && !replayed).then_some(0),
            cursor: -1,
            progress: progress.then(Default::default),
            _slot: slot,
            run,
            options,
            pending: Cursor::new(start.into_bytes()),
            finished: false,
        };
        Response::new(
            tiny_http::StatusCode(200),
            vec![
                "Content-Type: text/event-stream; charset=utf-8"
                    .parse()
                    .unwrap(),
                "X-Accel-Buffering: no".parse().unwrap(),
            ],
            reader,
            None,
            None,
        )
        .with_chunked_threshold(1)
        .boxed()
    } else {
        let state = run.wait_for_result();
        let id = state["run_id"].as_str().ok_or((500, "invalid_run"))?;
        match state["status"].as_str() {
            Some("completed") => json_reply(
                200,
                options.snapshot(&state).map_err(|_| (500, "invalid_run"))?,
            ),
            Some("waiting_for_approval" | "running" | "stopping") => json_reply(
                202,
                json!({"run_id":id,"status":state["status"],"poll":format!("/v1/runs/{id}")}),
            ),
            _ => json_reply(
                422,
                json!({"run_id":id,"error":{"type":"run_error","code":state["status"],"message":"Run did not complete"}}),
            ),
        }
    };
    transcript_header(&mut reply, &binding);
    headers.apply(&mut reply, replayed);
    Ok(reply)
}
/// Only text and nested text parts can enter the model as guidance.
pub(super) fn normalize_chat_content(input: &Value, depth: u8) -> String {
    if depth > 10 {
        return String::new();
    }
    match input {
        Value::String(s) => s.clone(),
        Value::Array(parts) => parts
            .iter()
            .filter_map(|p| {
                if p.is_object() {
                    let item = result_inputs::Item(p);
                    let kind = item.type_field().as_str()?.trim().to_ascii_lowercase();
                    if !matches_text_part_types(&kind) {
                        return None;
                    }
                    return item.text().as_str().map(str::to_owned);
                }
                Some(normalize_chat_content(p, depth + 1))
            })
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

const MODEL_ID: &str = super::api_server_openai_routes::LOCAL_MODEL;

/// Listener settings are read once, before admitting clients. A configuration
/// error must not reveal values from unrelated (potentially secret) fields.
struct ListenerSettings {
    audio: bool,
    origins: BrowserOrigins,
    progress: bool,
    limit: usize,
}
impl ListenerSettings {
    fn load() -> Result<Self, String> {
        let home = crate::amateras_constants::get_amateras_home()
            .map_err(|_| "cannot locate Gateway home")?;
        let config = crate::hermes_cli::config_backend::read_config_doc(&home)
            .map_err(|_| "cannot read Gateway config.yaml")?;
        // The local stdio provider has no remote catalog. Enable audio
        // only when the operator selects native input for this model.
        let audio = crate::agent::media_input::native_input(
            "audio",
            &json!({"api_mode":"chat_completions","config":{"agent":{"audio_input_mode":config["agent"]["audio_input_mode"]}}}),
        );
        let section = &config["platforms"]["api_server"];
        let setting = |key: &str| section["extra"].get(key).or_else(|| section.get(key));
        let origins = BrowserOrigins::configured(setting("cors_origins"))?;
        let progress = match std::env::var("AMATERAS_API_SERVER_TOOL_PROGRESS_EVENTS") {
            Ok(v) => Value::String(v),
            Err(std::env::VarError::NotPresent) => {
                setting("tool_progress_events").cloned().unwrap_or_default()
            }
            Err(_) => return Err("invalid AMATERAS_API_SERVER_TOOL_PROGRESS_EVENTS".into()),
        };
        let progress = super::api_server_request_options::coerce_request_bool(&progress, true);
        let raw = &config["gateway"]["api_server"]["max_concurrent_runs"];
        let limit = raw
            .as_i64()
            .or_else(|| raw.as_str()?.trim().parse::<i64>().ok())
            .unwrap_or(10)
            .max(0) as usize;
        Ok(Self {
            audio,
            origins,
            progress,
            limit,
        })
    }
}

struct BrowserOrigins(Vec<String>);
impl BrowserOrigins {
    fn configured(config: Option<&Value>) -> Result<Self, String> {
        let invalid = "invalid AMATERAS_API_SERVER_CORS_ORIGINS";
        let raw = match std::env::var("AMATERAS_API_SERVER_CORS_ORIGINS") {
            Ok(raw) => Value::String(raw),
            Err(std::env::VarError::NotPresent) => config.cloned().unwrap_or_default(),
            Err(_) => return Err("invalid AMATERAS_API_SERVER_CORS_ORIGINS".into()),
        };
        let mut list = Vec::new();
        let items: Vec<&str> = match &raw {
            Value::Null => vec![],
            Value::String(s) => s.split(',').collect(),
            Value::Array(v) => v
                .iter()
                .map(|item| item.as_str().ok_or(invalid))
                .collect::<Result<_, _>>()?,
            _ => return Err(invalid.into()),
        };
        for value in items.into_iter().map(str::trim).filter(|s| !s.is_empty()) {
            if value != "*" && !Self::valid(value) {
                return Err("invalid AMATERAS_API_SERVER_CORS_ORIGINS".into());
            }
            if !list.iter().any(|s| s == value) {
                list.push(value.to_owned());
            }
        }
        Ok(Self(list))
    }
    fn valid(s: &str) -> bool {
        if s == "null" {
            return true;
        }
        let Some((scheme, authority)) = s.split_once("://") else {
            return false;
        };
        if !matches!(scheme, "http" | "https") || authority.is_empty() {
            return false;
        }
        if authority.starts_with('[') {
            return authority.parse::<std::net::SocketAddrV6>().is_ok()
                || authority
                    .strip_prefix('[')
                    .and_then(|s| s.strip_suffix(']'))
                    .is_some_and(|s| s.parse::<std::net::Ipv6Addr>().is_ok());
        }
        let host = match authority.split_once(':') {
            Some((host, port))
                if !port.is_empty()
                    && port.bytes().all(|b| b.is_ascii_digit())
                    && port.parse::<u16>().is_ok() =>
            {
                host
            }
            Some(_) => return false,
            None => authority,
        };
        !host.is_empty()
            && host
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
    }
    fn allow(&self, req: &Request) -> Result<Option<String>, Failure> {
        let denied = (403, "origin_not_allowed");
        let Some(value) = header(req, "Origin")? else {
            return if req.method() == &Method::Options {
                Err(denied)
            } else {
                Ok(None)
            };
        };
        if !Self::valid(value) {
            return Err(denied);
        }
        if self.0.iter().any(|s| s == "*") {
            return Ok(Some("*".into()));
        }
        if self.0.iter().any(|s| s == value) {
            return Ok(Some(value.to_owned()));
        }
        Err(denied)
    }
    fn apply(reply: &mut Reply, value: &str) {
        if value != "*" {
            reply.add_header("Vary: Origin".parse::<tiny_http::Header>().unwrap());
        }
        reply.add_header(
            tiny_http::Header::from_bytes("Access-Control-Allow-Origin", value.as_bytes()).unwrap(),
        );
        for line in [
            "Access-Control-Allow-Methods: GET, POST, DELETE, OPTIONS, PATCH",
            "Access-Control-Allow-Headers: Authorization, Content-Type, Idempotency-Key, X-Hermes-Session-Id, X-Hermes-Session-Key, Last-Event-ID",
            "Access-Control-Expose-Headers: X-Hermes-Session-Id, X-Hermes-Session-Key, Idempotency-Replayed, Retry-After",
            "Access-Control-Max-Age: 600"
        ]{reply.add_header(line.parse::<tiny_http::Header>().unwrap());}
    }
}

fn capabilities(settings: &ListenerSettings) -> Value {
    let mut endpoints = json!({});
    for (name, method, path) in [
        ("session_stats", "GET", "/api/sessions/stats"),
        ("session_empty_count", "GET", "/api/sessions/empty/count"),
        (
            "session_timeline",
            "GET",
            "/api/sessions/{session_id}/timeline",
        ),
        (
            "session_messages_around",
            "GET",
            "/api/sessions/{session_id}/messages/around",
        ),
        (
            "session_latest_descendant",
            "GET",
            "/api/sessions/{session_id}/latest-descendant",
        ),
        ("session_export", "GET", "/api/sessions/{session_id}/export"),
        ("session_search", "GET", "/api/sessions/search"),
        ("usage_analytics", "GET", "/api/analytics/usage"),
        ("models_analytics", "GET", "/api/analytics/models"),
        ("ui_preferences", "GET", "/api/ui-preferences"),
        ("ui_preferences_update", "PATCH", "/api/ui-preferences"),
        ("health", "GET", "/health"),
        ("health_detailed", "GET", "/health/detailed"),
        ("skills", "GET", "/v1/skills"),
        ("toolsets", "GET", "/v1/toolsets"),
        (
            "session_model_lock",
            "POST",
            "/api/sessions/{session_id}/model",
        ),
        ("models", "GET", "/v1/models"),
        ("model_options", "GET", "/api/model/options"),
        ("chat_completions", "POST", "/v1/chat/completions"),
        ("responses", "POST", "/v1/responses"),
        ("response_get", "GET", "/v1/responses/{response_id}"),
        ("response_delete", "DELETE", "/v1/responses/{response_id}"),
        (
            "session_chat_stream",
            "POST",
            "/api/sessions/{session_id}/chat/stream",
        ),
        ("session_chat", "POST", "/api/sessions/{session_id}/chat"),
        ("sessions", "GET", "/api/sessions"),
        ("session_create", "POST", "/api/sessions"),
        ("session", "GET", "/api/sessions/{session_id}"),
        ("session_update", "PATCH", "/api/sessions/{session_id}"),
        ("session_delete", "DELETE", "/api/sessions/{session_id}"),
        (
            "session_messages",
            "GET",
            "/api/sessions/{session_id}/messages",
        ),
        (
            "session_message",
            "GET",
            "/api/sessions/{session_id}/messages/{message_id}",
        ),
        ("session_fork", "POST", "/api/sessions/{session_id}/fork"),
        ("runs", "POST", "/v1/runs"),
        ("run_status", "GET", "/v1/runs/{run_id}"),
        ("run_events", "GET", "/v1/runs/{run_id}/events"),
        ("run_stop", "POST", "/v1/runs/{run_id}/stop"),
        ("run_cancel", "POST", "/v1/runs/{run_id}/cancel"),
        ("run_steer", "POST", "/v1/runs/{run_id}/steer"),
        ("run_approval", "POST", "/v1/runs/{run_id}/approval"),
    ] {
        endpoints[name] = json!({"method":method,"path":path});
    }
    let mut features = json!({});
    for name in [
        "chat_completions",
        "chat_completions_streaming",
        "responses_api",
        "responses_streaming",
        "skills_api",
        "session_model_lock",
        "session_chat",
        "session_chat_streaming",
        "session_resources",
        "session_fork",
        "run_submission",
        "run_status",
        "run_events_sse",
        "run_stop",
        "run_cancel",
        "run_if_busy",
        "run_steer",
        "run_approval_response",
        "approval_events",
        "tool_progress_events",
        "model_options",
    ] {
        features[name] = json!(true);
    }
    for name in [
        "run_unknown_resolution",
        "reasoning_streaming",
        "jobs_admin",
        "admin_config_rw",
        "memory_write_api",
        "audio_api",
        "realtime_voice",
    ] {
        features[name] = json!(false);
    }
    features["session_timeline"] = true.into();
    features["session_export"] = true.into();
    features["session_stats"] = true.into();
    features["session_search"] = true.into();
    features["analytics"] = true.into();
    features["ui_preferences"] = true.into();
    features["cors"] = (!settings.origins.0.is_empty()).into();
    features["inline_audio_input"] = settings.audio.into();
    features["max_concurrent_runs"] = settings.limit.into();
    features["tool_progress_events_enabled"] = settings.progress.into();
    features["max_turn_request_bytes"] = MAX_REQUEST_BYTES.into();
    features["session_id_header"] = "X-Hermes-Session-Id".into();
    features["session_continuity_header"] = features["session_id_header"].clone();
    features["session_key_header"] = SESSION_KEY_HEADER.into();
    features["runs_idempotency"] = json!({"supported":true,"durable":true,"retention_seconds":super::api_server_run_idempotency::RETENTION_SECONDS});
    json!({
        "object":"hermes.api_server.capabilities","platform":"amateras-agent","model":MODEL_ID,
        "auth":{"type":"bearer","required":true},
        "runtime":{"mode":"server_agent","tool_execution":"server","split_runtime":false},
        "features":features,"endpoints":endpoints
    })
}

/// Per-listener UTC counters. Keep only durations, never request or reply data.
#[derive(Default)]
pub struct ApiMetrics {
    day: String,
    requests: u64,
    tokens: u64,
    last: Option<String>,
    latency: std::collections::VecDeque<std::time::Duration>,
}
impl ApiMetrics {
    fn rollover(&mut self, at: f64) -> String {
        let stamp = crate::cron::jobs_time::utc_iso(at);
        let day = stamp.split('T').next().unwrap_or_default();
        if self.day != day {
            self.day = day.into();
            self.requests = 0;
            self.tokens = 0;
            self.latency.clear();
        }
        stamp
    }
    /// Record exactly one executed turn, independently of any number of
    /// clients replaying its receipt or reading its event stream.
    pub fn record(&mut self, at: f64, usage: &Value, elapsed: std::time::Duration) {
        self.last = Some(self.rollover(at));
        self.requests = self.requests.saturating_add(1);
        self.tokens = self
            .tokens
            .saturating_add(usage["total_tokens"].as_u64().unwrap_or_default());
        if self.latency.len() == API_SERVER_LATENCY_SAMPLE_LIMIT {
            self.latency.pop_front();
        }
        self.latency.push_back(elapsed);
    }
    pub fn snapshot(&mut self, at: f64) -> Value {
        let stamp = self.rollover(at);
        // Nearest rank over the most recent 512 turns, rounded to 0.01 ms.
        let mut samples: Vec<_> = self.latency.iter().copied().collect();
        samples.sort_unstable();
        let rank = (samples.len() * 95).div_ceil(100);
        let p95 = rank
            .checked_sub(1)
            .map(|i| (samples[i].as_secs_f64() * 100_000.).round() / 100.);
        json!({"last_request_at":self.last,"last_heartbeat":stamp,"metrics_today":{
            "day":self.day,"requests":self.requests,"messages":self.requests,
            "tokens":self.tokens,"latency_p95_ms":p95}})
    }
}

// Only report the local listener and store. Never invoke the provider for a probe.
fn health(runs: Option<&Mutex<Runs>>) -> Value {
    let mut result =
        json!({"status":"ok","platform":"amateras-agent","version":env!("CARGO_PKG_VERSION")});
    if let Some(runs) = runs {
        let (busy, readable, status) = runs.lock().unwrap().health();
        let active = usize::from(busy);
        if !readable {
            result["status"] = json!("degraded");
        }
        result["gateway_state"] = json!("running");
        result["gateway_busy"] = json!(busy);
        result["active_agents"] = json!(active);
        result["gateway_drainable"] = true.into();
        result["exit_reason"] = Value::Null;
        result["last_heartbeat"] = status["last_heartbeat"].clone();
        result["updated_at"] = status["last_heartbeat"].clone();
        result["metrics_today"] = status["metrics_today"].clone();
        result["platforms"] =
            json!({"api_server":{"state":"connected","active_runs":active,"metrics":status}});
        result["api_server"] = status;
        result["pid"] = json!(std::process::id());
        result["readiness"] = json!({"status":result["status"],"checks":{
            "gateway":crate::gateway::readiness::probe_gateway(&result),
            "model":{"status":if MODEL_ID.trim().is_empty() {"degraded"} else {"ok"}},
            "run_store":{"status":if readable {"ok"} else {"degraded"}},
            "background_queues":{"status":"ok","active_api_runs":active,"queued_api_runs":result["api_server"]["queued_runs"]}
        }});
    }
    result
}

fn session_runtime(state: &Value) -> Value {
    state
        .get("runtime")
        .cloned()
        .unwrap_or_else(|| json!({"model":MODEL_ID}))
}
struct SessionStream {
    runtime: Value,
    _subscription: Subscription,
    run: Arc<super::api_server_runs::Run>,
    session: String,
    id: String,
    message: String,
    user: Value,
    cursor: i64,
    sequence: u64,
    pending: Cursor<Vec<u8>>,
    finished: bool,
}
impl SessionStream {
    fn open(
        slot: Subscription,
        run: Arc<super::api_server_runs::Run>,
        session: String,
        input: Value,
    ) -> Reply {
        let id = run.snapshot()["run_id"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        let mut body = Self {
            runtime: session_runtime(&run.snapshot()),
            _subscription: slot,
            run,
            session,
            message: format!("msg_{id}"),
            id,
            user: json!({"role":"user","content":input}),
            cursor: -1,
            sequence: 0,
            pending: Cursor::default(),
            finished: false,
        };
        let mut first = body.frame(
            "run.started",
            json!({"user_message":body.user,"runtime":body.runtime}),
        );
        first += &body.frame(
            "message.started",
            json!({"message":{"role":"assistant","id":body.message}}),
        );
        body.pending = Cursor::new(first.into_bytes());
        Response::new(
            tiny_http::StatusCode(200),
            vec![
                "Content-Type: text/event-stream; charset=utf-8"
                    .parse()
                    .unwrap(),
                "X-Accel-Buffering: no".parse().unwrap(),
            ],
            body,
            None,
            None,
        )
        .with_chunked_threshold(1)
        .boxed()
    }
    fn frame(&mut self, name: &str, mut data: Value) -> String {
        self.sequence += 1;
        data["session_id"] = self.session.as_str().into();
        data["run_id"] = self.id.as_str().into();
        data["seq"] = self.sequence.into();
        data["ts"] = super::api_server_runs::now().into();
        format!("event: {name}\ndata: {data}\n\n")
    }
    fn terminal(&mut self, name: &str, event: &Value) -> String {
        self.finished = true;
        let content = event["output"].as_str().unwrap_or_default();
        let mut common = json!({"message_id":self.message,"runtime":self.runtime});
        for key in [
            "completed",
            "partial",
            "interrupted",
            "error",
            "turn_exit_reason",
        ] {
            if let Some(v) = event.get(key) {
                common[key] = v.clone();
            }
        }
        let mut answer = common.clone();
        answer["content"] = content.into();
        common["messages"] = json!([self.user,{"role":"assistant","content":content}]);
        common["usage"] = event["usage"].clone();
        let mut result = self.frame("assistant.completed", answer);
        result += &self.frame(name, common);
        result += &self.frame("done", json!({}));
        result
    }
    fn next_frame(&mut self) -> String {
        use super::api_server_runs::StreamItem;
        loop {
            let event = match self
                .run
                .stream_item(self.cursor, std::time::Duration::from_secs(10))
            {
                StreamItem::KeepAlive => return ": keepalive\n\n".into(),
                StreamItem::Closed => {
                    self.finished = true;
                    let error = self.frame(
                        "error",
                        json!({"message":"Stream closed before a terminal event"}),
                    );
                    return error + &self.frame("done", json!({}));
                }
                StreamItem::Event(event) => event,
            };
            let seq = event["seq"].as_i64().unwrap_or(0);
            let mut result = if seq > self.cursor + 1 {
                self.frame("replay.truncated", json!({"oldest_retained_seq":seq}))
            } else {
                String::new()
            };
            self.cursor = seq;
            let name = event["event"].as_str().unwrap_or_default();
            result+=&match name{
                "message.delta"=>self.frame("assistant.delta",json!({"message_id":self.message,"delta":event["delta"]})),
                "tool.started"|"tool.completed"=>{
                    let name=if event["error"]==true{"tool.failed"}else{name};
                    self.frame(name,json!({"message_id":self.message,"tool_name":event["tool"],"tool_call_id":event["tool_call_id"],"preview":""}))
                }
                "approval.request"=>self.frame(name,json!({"message_id":self.message,"request_id":event["request_id"],"tool_name":event["tool"],"choices":event["choices"],"timeout_s":event["timeout_s"]})),
                "run.completed"|"run.failed"|"run.cancelled"|"run.interrupted"=>self.terminal(name,&event),
                _=>String::new(),
            };
            if !result.is_empty() {
                return result;
            }
        }
    }
}
impl std::io::Read for SessionStream {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        if out.is_empty() {
            return Ok(0);
        }
        let n = self.pending.read(out)?;
        if n != 0 || self.finished {
            return Ok(n);
        }
        self.pending = Cursor::new(self.next_frame().into_bytes());
        self.pending.read(out)
    }
}
fn session_turn(body: &Value, audio: bool) -> Result<Value, Failure> {
    let invalid = (400, "invalid_session_message");
    for key in body.as_object().ok_or(invalid)?.keys() {
        if !matches!(
            key.as_str(),
            "message"
                | "input"
                | "system_message"
                | "instructions"
                | "model_options"
                | "model"
                | "provider"
                | "require_model_lock"
                | "author"
        ) {
            return Err((400, "unsupported_session_field"));
        }
    }
    let lock = match body.get("require_model_lock") {
        Some(Value::Bool(v)) => *v,
        None => false,
        _ => return Err((400, "invalid_model_lock")),
    };
    if !lock && body.get("provider").is_some_and(|s| s != "stdio") {
        return Err((400, "unsupported_provider"));
    }
    if !lock && body.get("model").is_some_and(|model| model != MODEL_ID) {
        return Err((400, "unsupported_model"));
    }
    if body.get("message").is_some() && body.get("input").is_some() {
        return Err(invalid);
    }
    let value = body
        .get("message")
        .or_else(|| body.get("input"))
        .ok_or((400, "missing_message"))?;
    if !value.is_string() && !value.is_array() {
        return Err(invalid);
    }
    if let Some(parts) = value.as_array() {
        for part in parts {
            if part.is_string() {
                continue;
            }
            match part["type"].as_str() {
                Some("text" | "input_text")
                    if part["text"].is_string()
                        && part.as_object().is_some_and(|o| o.len() == 2) => {}
                Some("input_audio") if audio => {
                    super::api_server_media_parts::validate_local_audio(part)
                        .map_err(|_| invalid)?
                }
                Some("image_url" | "input_image") => {
                    super::api_server_media_parts::validate_local_image(part)
                        .map_err(|_| invalid)?
                }
                _ => return Err(invalid),
            }
        }
    }
    let content = super::api_server_openai_routes::normalize_multimodal_content(value, audio)
        .map_err(|_| invalid)?;
    if content.as_str().is_some_and(|s| s.trim().is_empty()) {
        return Err((400, "missing_message"));
    }
    let mut turn = json!({"input":content});
    if lock {
        let mut config = json!({});
        for key in ["model", "provider", "model_options"] {
            if let Some(value) = body.get(key) {
                config[key] = value.clone();
            }
        }
        super::api_server_store::lock_options(&config)?;
        turn["require_model_lock"] = true.into();
    }
    if !body["author"].is_null() {
        if !body["author"].is_object() {
            return Err((400, "invalid_author"));
        }
        if let Some(author) = crate::agent::turn_author::parse_turn_author(&body["author"]) {
            turn["author"] = author;
        }
    }
    if body.get("instructions").is_some() && body.get("system_message").is_some() {
        return Err((400, "conflicting_instructions"));
    }
    if let Some(prompt) = body
        .get("system_message")
        .or_else(|| body.get("instructions"))
    {
        let prompt = prompt.as_str().ok_or((400, "invalid_system_message"))?;
        if !prompt.trim().is_empty() {
            turn["instructions"] = prompt.into();
        }
    }
    if let Some(options) = body.get("model_options") {
        turn["model_options"] = options.clone();
    }
    Ok(turn)
}
fn session_chat(
    req: &mut Request,
    runs: &Mutex<Runs>,
    encoded: &str,
    stream: bool,
    audio: bool,
) -> Result<Reply, Failure> {
    let id = super::api_server_store::chat_id(encoded)?;
    let headers = AdmissionHeaders::parse(req)?;
    let turn = session_turn(&read_json_limited(req, MAX_REQUEST_BYTES)?, audio)?;
    if stream {
        if !request_version_supports_stream(req) {
            return Err((400, "stream_requires_http_1_1"));
        }
        let slot = Subscription::acquire()?;
        let input = turn["input"].clone();
        let (run, replayed) = runs.lock().unwrap().admit_session(&id, turn, &headers)?;
        let mut reply = SessionStream::open(slot, run, id, input);
        if let Ok(header) = tiny_http::Header::from_bytes("X-Hermes-Session-Id", encoded.as_bytes())
        {
            reply.add_header(header);
        }
        headers.apply(&mut reply, replayed);
        return Ok(reply);
    }
    let _slot = WaitSlot::acquire()?;
    let (run, replayed) = runs.lock().unwrap().admit_session(&id, turn, &headers)?;
    let state = run.wait_for_result();
    let run_id = state["run_id"].as_str().ok_or((500, "invalid_run"))?;
    let mut reply = match state["status"].as_str() {
        Some("completed") => json_reply(
            200,
            json!({"object":"hermes.session.chat.completion","status":"completed",
            "session_id":id,"run_id":run_id,"message":{"role":"assistant","content":state["output"]},
            "usage":state["usage"],"runtime":session_runtime(&state)}),
        ),
        Some("waiting_for_approval" | "running" | "stopping") => json_reply(
            202,
            json!({"session_id":id,"run_id":run_id,"status":state["status"],"poll":format!("/v1/runs/{run_id}")}),
        ),
        _ => json_reply(
            422,
            json!({"session_id":id,"run_id":run_id,"error":{"code":"run_error","message":"Run did not complete"}}),
        ),
    };
    if let Ok(header) = tiny_http::Header::from_bytes("X-Hermes-Session-Id", encoded.as_bytes()) {
        reply.add_header(header);
    }
    headers.apply(&mut reply, replayed);
    Ok(reply)
}

fn route(
    req: &mut Request,
    secret: &str,
    runs: &Mutex<Runs>,
    settings: &ListenerSettings,
) -> Result<Reply, Failure> {
    if !authenticated(req, secret) {
        return Err((401, "invalid_api_key"));
    }
    // Match the path on every method. A query may supply read options,
    // but is never part of a resource identifier or the replay identity.
    let (path, query) = req.url().split_once('?').unwrap_or((req.url(), ""));
    if req.method() == &Method::Post {
        let stream = path.ends_with("/chat/stream");
        let suffix = if stream { "/chat/stream" } else { "/chat" };
        if let Some(encoded) = path
            .strip_prefix("/api/sessions/")
            .and_then(|s| s.strip_suffix(suffix))
            .map(str::to_owned)
        {
            return session_chat(req, runs, &encoded, stream, settings.audio);
        }
    }
    if path == "/api/sessions/search" && req.method() == &Method::Get {
        use crate::hermes_cli::{
            web_deps::Invocation, web_routers::sessions::SearchQuery, web_server,
        };
        let matched = web_server::resolve("GET", req.url(), "")
            .map_err(|status| (status, "invalid_search"))?;
        // Preserve the pre-existing resource URL of a session named "search".
        if matched.query.contains_key("q") {
            let call = Invocation {
                request: &matched,
                principal: None,
                json: None,
                raw: &[],
                content_type: None,
            };
            let q = SearchQuery::parse(&call, "default")
                .map_err(|status| (status, "invalid_search"))?;
            let store = runs.lock().unwrap().store.clone();
            return Ok(json_reply(200, store.search_sessions(&q)?));
        }
    }
    if matches!(path, "/api/analytics/usage" | "/api/analytics/models") {
        use crate::hermes_cli::{web_deps::Invocation, web_routers::analytics, web_server};
        if req.method() != &Method::Get {
            return Err((405, "method_not_allowed"));
        }
        let matched = web_server::resolve("GET", req.url(), "")
            .map_err(|status| (status, "invalid_analytics_query"))?;
        let call = Invocation {
            request: &matched,
            principal: None,
            json: None,
            raw: &[],
            content_type: None,
        };
        let (days, models) = analytics::options(&call, "default")
            .map_err(|status| (status, "invalid_analytics_query"))?;
        let store = runs.lock().unwrap().store.clone();
        return Ok(json_reply(200, store.analytics(days, models)?));
    }
    if path == "/api/ui-preferences" {
        use crate::hermes_cli::web_routers::ui_preferences::Preferences;
        let fail = |code| {
            (
                code,
                match code {
                    400 => "invalid_preference",
                    422 => "invalid_preferences_patch",
                    _ => "preferences_unavailable",
                },
            )
        };
        let store = Preferences::local().map_err(fail)?;
        let doc = match req.method() {
            Method::Get => store.get(),
            Method::Patch => {
                let mime = header(req, "Content-Type")?
                    .unwrap_or_default()
                    .split(';')
                    .next()
                    .unwrap_or_default()
                    .trim();
                if !mime.eq_ignore_ascii_case("application/json") {
                    return Err((415, "expected_json"));
                }
                let body = read_json_limited(req, MAX_REQUEST_BYTES)?;
                store.patch(&body)
            }
            _ => return Err((405, "method_not_allowed")),
        }
        .map_err(fail)?;
        return Ok(json_reply(200, doc));
    }
    if path == "/api/sessions" || path.starts_with("/api/sessions/") {
        let method = req.method().as_str().to_owned();
        let url = req.url().to_owned();
        let body = if matches!(method.as_str(), "POST" | "PATCH") {
            read_json(req)?
        } else {
            Value::Null
        };
        if method == "GET" {
            let store = runs.lock().unwrap().store.clone();
            let (code, value) = store.session_request(&method, &url, &body)?;
            return Ok(json_reply(code, value));
        }
        let runs = runs.lock().unwrap();
        let (code, value) = runs.store.session_request(&method, &url, &body)?;
        return Ok(json_reply(code, value));
    }
    if path == "/api/jobs" || path.starts_with("/api/jobs/") {
        let method = req.method().as_str().to_owned();
        let url = req.url().to_owned();
        let body = if matches!(method.as_str(), "POST" | "PATCH") && req.body_length() != Some(0) {
            read_json(req)?
        } else {
            json!({})
        };
        let result = super::api_server_cron_jobs::local_jobs(&method, &url, &body)?;
        return Ok(json_reply(200, result));
    }
    if let Some(id) = path.strip_prefix("/v1/responses/") {
        let delete = req.method() == &Method::Delete;
        if delete || req.method() == &Method::Get {
            return Ok(json_reply(
                200,
                runs.lock().unwrap().stored_response(id, delete)?,
            ));
        }
    }
    if req.method() == &Method::Post {
        match path {
            "/v1/chat/completions" => return completion(req, runs, true, settings),
            "/v1/responses" => return completion(req, runs, false, settings),
            _ => (),
        }
    }
    let actor = crate::gateway::approval_actor::Actor::local_operator();
    if req.method() == &Method::Post && path == "/v1/runs" {
        let headers = AdmissionHeaders::parse(req)?;
        let (body, binding) = bound_input(req, false)?;
        let (value, replayed) = runs
            .lock()
            .unwrap()
            .admit(body, &headers, &actor, &binding)?;
        let mut reply = json_reply(202, value);
        transcript_header(&mut reply, &binding);
        headers.apply(&mut reply, replayed);
        return Ok(reply);
    }
    if req.method() == &Method::Post {
        let (id, action) = path
            .strip_prefix("/v1/runs/")
            .and_then(|s| s.split_once('/'))
            .filter(|(id, a)| {
                !id.is_empty() && matches!(*a, "approval" | "stop" | "cancel" | "steer")
            })
            .ok_or((404, "not_found"))?;
        if matches!(action, "cancel" | "stop") {
            let state = runs.lock().unwrap().withdraw(id, action == "stop")?;
            return Ok(json_reply(200, state));
        }
        let run = runs.lock().unwrap().find(id)?;
        let result = match action {
            "steer" => run.steer(&read_json(req)?)?,
            _ => run.respond(&read_json(req)?, &actor)?,
        };
        return Ok(json_reply(200, result));
    }
    if req.method() != &Method::Get {
        return Err((404, "not_found"));
    }
    match path {
        "/health" | "/v1/health" => return Ok(json_reply(200, health(None))),
        "/health/detailed" => return Ok(json_reply(200, health(Some(runs)))),
        "/v1/capabilities" => return Ok(json_reply(200, capabilities(settings))),
        "/api/model/options" => {
            let include = query
                .split('&')
                .find_map(|s| s.strip_prefix("include_unconfigured="))
                .map(|raw| {
                    super::api_server_request_options::coerce_request_bool(&Value::from(raw), true)
                })
                .unwrap_or(true);
            let home = crate::amateras_constants::get_amateras_home()
                .map_err(|_| (503, "model_options_unavailable"))?;
            let options = crate::hermes_cli::inventory::load_model_options(&home, include)
                .map_err(|msg| (503, msg))?;
            return Ok(json_reply(200, options));
        }
        "/v1/skills" => {
            let rows =
                crate::hermes_cli::skills_hub::gateway_inventory().map_err(|msg| (500, msg))?;
            return Ok(json_reply(200, json!({"object":"list","data":rows})));
        }
        "/v1/toolsets" => return Ok(json_reply(200, runs.lock().unwrap().local_toolsets())),
        "/v1/models" => {
            return Ok(json_reply(
                200,
                json!({"object":"list","data":[{
                    "id":MODEL_ID,"object":"model","created":super::api_server_runs::now() as u64,
                    "owned_by":"amateras","permission":[],"root":MODEL_ID,"parent":null
                }]}),
            ))
        }
        _ => (),
    }
    let rest = path.strip_prefix("/v1/runs/").ok_or((404, "not_found"))?;
    let (id, events) = rest
        .strip_suffix("/events")
        .map_or((rest, false), |id| (id, true));
    let run = runs.lock().unwrap().find(id)?;
    if !events {
        return Ok(json_reply(200, run.snapshot()));
    }
    let raw = header(req, "Last-Event-ID")?
        .filter(|v| !v.is_empty())
        .or_else(|| query.split('&').find_map(|p| p.strip_prefix("last_seq=")));
    let cursor = raw
        .and_then(|s| s.trim().parse::<i64>().ok())
        .unwrap_or(-1)
        .max(-1);
    if request_version_supports_stream(req)
        && header(req, "Accept")?.is_some_and(|accept| {
            accept.split(',').any(|s| {
                let mut parts = s.split(';');
                parts
                    .next()
                    .is_some_and(|v| v.trim().eq_ignore_ascii_case("text/event-stream"))
                    && !parts.any(|p| {
                        p.trim()
                            .strip_prefix("q=")
                            .and_then(|q| q.parse::<f32>().ok())
                            == Some(0.)
                    })
            })
        })
    {
        return RunEvents::open(run, cursor, raw.is_some());
    }
    let _slot = Subscription::acquire()?;
    let frame = if let Some(event) = run.next_event(cursor) {
        format!("id: {}\ndata: {event}\n\n", event["seq"])
    } else if cursor >= 0 {
        String::new()
    } else {
        ": pending\n\n".into()
    };
    Ok(Response::from_string(frame).boxed().with_header(
        "Content-Type: text/event-stream"
            .parse::<tiny_http::Header>()
            .unwrap(),
    ))
}

// tiny_http's default chunk encoder can buffer a small event until the
// entire response finishes. Flush each chunk before waiting for input.
fn write_events(req: Request, reply: Reply) -> std::io::Result<()> {
    use std::io::{Read, Write};
    let mut out = req.into_writer();
    write!(out, "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n")?;
    for h in reply.headers() {
        write!(out, "{h}\r\n")?;
    }
    write!(out, "\r\n")?;
    let mut reader = reply.into_reader();
    let mut buf = [0u8; 8192];
    loop {
        let n = reader.read(&mut buf)?;
        write!(out, "{n:x}\r\n")?;
        out.write_all(&buf[..n])?;
        out.write_all(b"\r\n")?;
        out.flush()?;
        if n == 0 {
            return Ok(());
        }
    }
}

pub fn serve(port: u16) -> Result<(), String> {
    let key = std::env::var("AMATERAS_API_SERVER_KEY")
        .ok()
        .filter(|k| !k.is_empty() && k.bytes().all(|b| b.is_ascii_graphic()))
        .ok_or("set AMATERAS_API_SERVER_KEY to a nonempty visible ASCII token")?;
    let handle = crate::gateway::run_api::start_gateway_api(
        std::net::SocketAddr::from(([127, 0, 0, 1], port)),
        false,
    )
    .map_err(|err| match err {
        crate::gateway::run_api::BindFailure::Primary(e)
        | crate::gateway::run_api::BindFailure::Companion(e) => e.to_string(),
    })?;
    handle
        .socket
        .set_nonblocking(false)
        .map_err(|e| e.to_string())?;
    let bound = handle.socket.local_addr().map_err(|e| e.to_string())?;
    let server = Arc::new(Server::from_listener(handle.socket, None).map_err(|e| e.to_string())?);
    let settings = ListenerSettings::load()?;
    let runs = Mutex::new(Runs::open(&key, bound, settings.limit, settings.audio)?);
    eprintln!("Listening on http://{}", server.server_addr());

    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                for mut request in server.incoming_requests() {
                    let allowed = settings.origins.allow(&request);
                    let result = match &allowed {
                        Err(e) => Err(*e),
                        Ok(_) if request.method() == &Method::Options => {
                            Ok(Response::empty(200).boxed())
                        }
                        Ok(_) => route(&mut request, &key, &runs, &settings),
                    };
                    let mut reply = result.unwrap_or_else(|(status, code)| {
                        let error = json!({
                            "message": code, "type": "invalid_request_error",
                            "param": null, "code": code
                        });
                        if code == "rate_limit_exceeded" {
                            let mut error = error;
                            error["type"] = "rate_limit_error".into();
                            json_reply(status, json!({"error":error}))
                                .with_header("Retry-After: 1".parse::<tiny_http::Header>().unwrap())
                        } else {
                            json_reply(status, json!({"error":error}))
                        }
                    });
                    if let Ok(Some(value)) = allowed {
                        BrowserOrigins::apply(&mut reply, &value);
                    }
                    reply.add_header(
                        "Cache-Control: no-store"
                            .parse::<tiny_http::Header>()
                            .unwrap(),
                    );
                    for key in [
                        "Content-Security-Policy",
                        "Permissions-Policy",
                        "X-Content-Type-Options",
                        "X-Frame-Options",
                        "X-XSS-Protection",
                        "Referrer-Policy",
                    ] {
                        if let Some(value) = lookup_security_headers(key) {
                            if let Ok(h) = tiny_http::Header::from_bytes(key, value) {
                                reply.add_header(h);
                            }
                        }
                    }
                    if reply.data_length().is_none()
                        && reply.headers().iter().any(|h| {
                            h.field.equiv("Content-Type")
                                && h.value.as_str().starts_with("text/event-stream")
                        })
                        && request_version_supports_stream(&request)
                    {
                        let _ = write_events(request, reply);
                    } else {
                        let _ = request.respond(reply);
                    }
                }
            });
        }
    });
    Ok(())
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[
        Input::new("API_SERVER_CORS_ORIGINS", InputType::Text, None),
        Input::new("API_SERVER_HOST", InputType::Text, None),
        Input::new("API_SERVER_PORT", InputType::Integer, None),
    ]
};

crate::hermes_cli::config::readers! {
    ModelConfig {
        browser_model_lock,
    }
    RouteCfg {
        model,
        provider,
    }
}

pub fn matches_true_request_bool_strings(value: &str) -> bool {
    matches!(value, "1" | "true" | "yes" | "on")
}

pub fn lookup_media_mime(key: &str) -> Option<&'static str> {
    match key {
        ".png" => Some("image/png"),
        ".jpg" | ".jpeg" => Some("image/jpeg"),
        ".gif" => Some("image/gif"),
        ".webp" => Some("image/webp"),
        ".bmp" => Some("image/bmp"),
        _ => None,
    }
}

pub fn lookup_security_headers(key: &str) -> Option<&'static str> {
    match key {
        "Content-Security-Policy" => Some("default-src 'none'; frame-ancestors 'none'"),
        "Permissions-Policy" => Some("camera=(), microphone=(), geolocation=()"),
        "Strict-Transport-Security" => Some("max-age=31536000; includeSubDomains"),
        "X-Content-Type-Options" => Some("nosniff"),
        "X-Frame-Options" => Some("DENY"),
        "X-XSS-Protection" => Some("0"),
        "Referrer-Policy" => Some("no-referrer"),
        _ => None,
    }
}

pub fn matches_text_part_types(value: &str) -> bool {
    matches!(value, "text" | "input_text" | "output_text")
}

pub const ORDERED_RUNTIME_AGENT_OVERRIDE_KEYS: &[&str] = &[
    "api_key",
    "base_url",
    "provider",
    "api_mode",
    "command",
    "args",
    "credential_pool",
    "capabilities",
    "request_overrides",
];

pub fn matches_false_request_bool_strings(value: &str) -> bool {
    matches!(value, "0" | "false" | "no" | "off")
}

pub fn matches_file_part_types(value: &str) -> bool {
    matches!(value, "file" | "input_file")
}

pub fn matches_image_part_types(value: &str) -> bool {
    matches!(value, "image_url" | "input_image")
}

pub const ORDERED_USAGE_TOKEN_KEYS: &[&str] = &["input_tokens", "output_tokens", "total_tokens"];

crate::native::inputs::fields! {
    Body {
        deliver => "local",
        end_reason,
        id,
        input,
        instructions,
        message,
        metadata,
        model,
        model_id,
        model_options,
        name || "",
        provider,
        provider_id,
        repeat,
        require_model_lock,
        schedule || "",
        session_id,
        skills,
        source || "api_server",
        system_message,
        system_prompt,
        title,
    }
    Event {
        allow_permanent,
        allow_session,
        smart_denied,
    }
    Extra {
        direct_model_requests,
        model_routes,
        port,
        tool_progress_events,
    }
    Kwargs {
        is_error,
        tool_call_id,
    }
    Message {
        display_kind,
        display_metadata || {},
    }
    ModelOptions {
        fast,
        reasoning,
        service_tier,
    }
    Payload {
        effective_model,
        effective_provider,
        model,
        model_id,
        model_lock,
        provider,
        provider_id,
        requested,
        route_source,
    }
    RuntimeKwargs {
        provider,
    }
    Usage {
        runtime || {},
        total_tokens || 0,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Item {
        text => "",
        type_field ["type"] || "",
    }
    Record {
        error,
        reason,
        reply || "",
    }
    Result {
        final_response => "",
        runtime || {},
        session_id,
    }
    Session {
        model,
        model_config,
        system_prompt,
    }
    Status {
        status,
    }
}

pub const DEFAULT_PORT: usize = 8642;
pub const BIND_ATTEMPTS: usize = 5;
pub const MAX_REQUEST_BYTES: usize = 10_000_000;
pub const CHAT_COMPLETIONS_SSE_KEEPALIVE_SECONDS: f64 = 10.0;
pub const API_SERVER_HEARTBEAT_SECONDS: f64 = 30.0;
pub const API_SERVER_LATENCY_SAMPLE_LIMIT: usize = 512;
pub const MEDIA_DATA_URL_MAX_BYTES: usize = 5 * 1024 * 1024;

crate::native::inputs::fields! {
    @module runtime_inputs;
    AgentOverrides {
        requested_model,
        requested_provider,
    }
    RequestedRuntime {
        model,
        provider,
    }
    Route {
        base_url,
        model,
        provider,
    }
    Runtime {
        active_agents => 0,
        args || [],
        capabilities || {},
        exit_reason,
        gateway_state,
        platforms => {},
        provider,
        request_overrides || {},
        route_source || "global",
        updated_at,
    }
    RuntimeRequest {
        persisted_lock,
        require_model_lock,
    }
    Source {
        model,
        system_prompt,
        title || "fork",
    }
}

crate::native::inputs::required! {
    Body {
        archived,
        end_reason,
        title,
        unread,
    }
    Ctx {
        body,
        gateway_session_key,
        lock_active,
        run_kwargs,
        runtime_request,
        session_id,
        user_message,
    }
    Item {
        fp,
        resp,
    }
    Owner {
        session_id,
    }
    Record {
        status,
    }
    Reservation {
        active,
        detached,
    }
    RuntimeKwargs {
        provider,
    }
    RuntimeRequest {
        model_options,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Body {
        archived ["archived"],
        title ["title"],
        unread ["unread"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Body {
        id_or_session_id ["id", "session_id"],
        message_or_input ["message", "input"],
        model_or_model_id ["model", "model_id"],
        provider_or_provider_id ["provider", "provider_id"],
        system_message_or_instructions ["system_message", "instructions"],
    }
    Payload {
        model_or_model_id_or_effective_model ["model", "model_id", "effective_model"],
        provider_or_provider_id_or_effective_provider ["provider", "provider_id", "effective_provider"],
    }
    Requested {
        model_or_provider ["model", "provider"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Lock {
        confirmed,
        model_options,
        route_source,
    }
    ModelConfig {
        browser_model_lock,
        delegate_from ["_delegate_from"],
    }
    Platforms {
        api_server => {},
    }
    Reasoning {
        effort,
        enabled,
    }
    Requested {
        model,
        provider,
    }
    RouteCfg {
        model,
        provider,
    }
    SessionOverride {
        base_url,
        provider,
    }
}

crate::native::inputs::assign! {
    AgentKwargs {
        set_service_tier ["service_tier"],
    }
    AgentOverrides {
        set_model_options ["model_options"],
    }
    ApiPlatform {
        set_metrics ["metrics"],
    }
    ConversationKwargs {
        set_relay_metadata ["relay_metadata"],
    }
    Kwargs {
        set_repeat ["repeat"],
        set_skills ["skills"],
    }
    Payload {
        set_has_model_config ["has_model_config"],
        set_has_system_prompt ["has_system_prompt"],
        set_is_internal_child ["is_internal_child"],
        set_tool_call_id ["tool_call_id"],
    }
    Platforms {
        set_api_server ["api_server"],
    }
    Projected {
        set_content ["content"] => "",
        set_display_kind ["display_kind"] => "hidden",
    }
    Reservation {
        set_active ["active"] => false,
        set_detached ["detached"] => true,
    }
    Result {
        set_compressed ["_compressed"] => true,
        set_model_lock ["model_lock"],
        set_requested ["requested"],
        set_runtime ["runtime"],
        set_session_id ["session_id"],
    }
    Route {
        set_provider ["provider"],
    }
    Runtime {
        set_requested ["requested"],
        set_route_source ["route_source"],
    }
    RuntimeKwargs {
        set_provider ["provider"],
    }
    RuntimeOptions {
        set_reasoning_config ["reasoning_config"],
        set_service_tier ["service_tier"],
    }
    RuntimeRequest {
        set_require_model_lock ["require_model_lock"] => true,
    }
    Usage {
        set_runtime ["runtime"],
    }
}

crate::native::inputs::checks! {
    Body {
        has_end_reason ["end_reason"] truthy,
    }
    Event {
        allow_permanent_is_not_false ["allow_permanent"] ne => false,
        allow_session_is_not_false ["allow_session"] ne => false,
        has_smart_denied ["smart_denied"] truthy,
    }
    Message {
        display_kind_is_hidden ["display_kind"] eq => "hidden",
    }
    ModelConfig {
        delegate_from_is_not_null ["_delegate_from"] ne => null,
    }
    Requested {
        has_model ["model"] truthy,
        has_provider ["provider"] truthy,
    }
    Route {
        has_model ["model"] truthy,
    }
    RuntimeRequest {
        has_model_options ["model_options"] truthy,
        has_persisted_lock ["persisted_lock"] truthy,
        has_require_model_lock ["require_model_lock"] truthy,
        route_source_is_global ["route_source"] eq => "global",
    }
    Session {
        has_model_config ["model_config"] truthy,
        has_system_prompt ["system_prompt"] truthy,
    }
}

crate::native::inputs::normalized! {
    Body {
        name_strip ["name"] trim false true => "",
        schedule_strip ["schedule"] trim false true => "",
    }
    Item {
        type_field_strip_lower ["type"] trim_lower true true => "",
    }
    Part {
        text_strip ["text"] trim true true => "",
        type_field_strip_lower ["type"] trim_lower true true => "",
    }
}
