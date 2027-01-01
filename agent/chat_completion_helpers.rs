//! Provider-neutral request accounting, SSE errors and chat delta assembly.
use super::chat_completion_helpers_tool_calls::ToolCallAccumulator;
use super::repetition_guard::RunawayStreamWatch;
use serde_json::{json, Value};
pub const HIGH_EFFORT_SILENCE_FLOOR_SECONDS: f64 = 300.;
pub const CODEX_FIRST_PROGRESS_TIMEOUT_SECONDS: f64 = 300.;
pub(crate) fn has_route(options: &Value) -> bool {
    [
        "provider",
        "model",
        "base_url",
        "profile",
        "profiles",
        "config",
        "supports_vision",
        "supports_vision_tool_messages",
    ]
    .iter()
    .any(|key| !options[*key].is_null())
}

pub fn prepare_chat_history(rows: &[Value], options: &Value) -> Vec<Value> {
    let mut wire = super::reasoning_carriers::for_request(rows, options);
    super::vision_message_prep::VisionMessagePrep::default().prepare_messages(&mut wire, options);
    wire
}

fn chars(v: &Value, cost: usize) -> usize {
    match v {
        Value::Null => 0,
        Value::Object(map) => match v["type"].as_str() {
            Some("image" | "input_image" | "image_url")
                if ["image_url", "image", "source", "file_id"]
                    .iter()
                    .any(|&k| map.contains_key(k)) =>
            {
                cost * 4
                    + result_inputs::Part(v)
                        .text()
                        .as_str()
                        .unwrap_or_default()
                        .chars()
                        .count()
            }
            Some("video_url") => cost * 4 * 32,
            _ => map
                .iter()
                .map(|(k, x)| k.chars().count() + 6 + chars(x, cost))
                .sum(),
        },
        Value::Array(a) => a.iter().map(|x| chars(x, cost) + 2).sum(),
        Value::String(s) => s.chars().count(),
        _ => v.to_string().len(),
    }
}
pub fn estimate_request_context_tokens(payload: &Value) -> usize {
    estimate_with_image_cost(payload, 1500)
}
pub fn estimate_with_image_cost(p: &Value, cost: usize) -> usize {
    let count = |v: &Value| chars(v, cost.min(1_000_000));
    let total = if let Some(a) = p.as_array() {
        a.iter().map(count).sum::<usize>()
    } else if let Some(a) = runtime_inputs::ApiPayload(p).messages().as_array() {
        a.iter().map(count).sum::<usize>() + count(runtime_inputs::ApiPayload(p).tools())
    } else if p.get("input").is_some() {
        count(&p["input"])
            + count(&p["instructions"])
            + count(runtime_inputs::ApiPayload(p).tools())
    } else if let Some(map) = p.as_object() {
        map.values().map(count).sum()
    } else {
        count(p)
    };
    total / 4
}
pub fn openai_codex_stale_timeout_floor(tokens: usize) -> f64 {
    match tokens {
        100001.. => 1200.,
        50001.. => 900.,
        10001.. => 600.,
        _ => 0.,
    }
}
pub fn bound_openai_codex_stale_timeout(base: f64, tokens: usize) -> f64 {
    let hard = std::env::var("AMATERAS_CODEX_HARD_TIMEOUT_SECONDS")
        .ok()
        .and_then(|s| s.parse::<f64>().ok())
        .unwrap_or(1500.);
    bounded_codex_timeout(base, tokens, hard)
}
pub(crate) fn bounded_codex_timeout(base: f64, tokens: usize, hard: f64) -> f64 {
    let timeout = base.max(openai_codex_stale_timeout_floor(tokens));
    if hard > 0. {
        timeout.min(hard)
    } else {
        timeout
    }
}
pub fn scale_stale_timeout_for_context(base: f64, tokens: usize) -> f64 {
    match tokens {
        100001.. => base.max(300.),
        50001.. => base.max(240.),
        _ => base,
    }
}
pub fn cap_to_run_budget(timeout: f64, remaining: Option<f64>) -> f64 {
    remaining
        .filter(|n| n.is_finite())
        .map_or(timeout, |n| timeout.min((n * 0.5).max(60.)))
}
pub fn cloud_stale_timeout(base: f64, request: &Value) -> f64 {
    let model = request["model"]
        .as_str()
        .filter(|v| !v.is_empty())
        .or_else(|| request["modelId"].as_str())
        .unwrap_or_default();
    let floor = super::reasoning_timeouts::get_reasoning_stale_timeout_floor(model)
        .or_else(|| super::reasoning_timeouts::bedrock_floor(request["modelId"].as_str()?));
    scale_stale_timeout_for_context(base, estimate_request_context_tokens(request))
        .max(floor.unwrap_or_default())
}
/// Local stdio waits for input rather than opening a network connection.
/// An explicit general stream timeout uses the context and reasoning floors.
pub fn local_stream_deadlines(
    request: &Value,
    config: &Value,
    env: impl Fn(&str) -> Option<String>,
) -> (f64, f64) {
    let seconds = |name: &str| {
        env(name)
            .and_then(|s| s.trim().parse::<f64>().ok())
            .filter(|v| v.is_finite() && *v > 0.)
    };
    let stale = if let Some(base) = seconds("AMATERAS_STREAM_STALE_TIMEOUT") {
        cloud_stale_timeout(base, request)
    } else {
        seconds("AMATERAS_LOCAL_STREAM_STALE_TIMEOUT")
            .or_else(|| {
                config["agent"]["local_stream_stale_timeout"]
                    .as_f64()
                    .filter(|v| v.is_finite() && *v > 0.)
            })
            .unwrap_or(900.)
    };
    (
        stale,
        super::stream_max_lifetime::resolve_stream_max_lifetime(config, Some(stale)),
    )
}

/// Status and provisional updates. Warnings are not model output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StreamEvent {
    Warning(String),
    Wait(String),
    Text(String),
    ToolStarted(String),
}

struct WaitLine<'a> {
    notify: &'a mut dyn FnMut(StreamEvent),
    visible: bool,
}
impl WaitLine<'_> {
    fn update(&mut self, text: &str) {
        if self.visible || !text.is_empty() {
            self.visible = !text.is_empty();
            (self.notify)(StreamEvent::Wait(text.into()));
        }
    }
}
impl Drop for WaitLine<'_> {
    fn drop(&mut self) {
        self.update("");
    }
}

pub(crate) const REPETITION_ERROR: &str = "runaway repetition in model response";
pub(crate) enum ReaderUpdate {
    Reading(Value),
    Progress(Vec<StreamEvent>),
    Runaway,
}

/// Adapt a host-owned Converse event iterator to the same stale and interrupt
/// monitor as other model calls. Reasoning fragments never go to the text sink.
pub fn interruptible_converse_stream<I>(
    control: &super::interrupt_control::InterruptControl,
    deadlines: (f64, f64),
    model: String,
    notify: &mut dyn FnMut(StreamEvent),
    events: I,
) -> Result<super::transports::types::NormalizedResponse, String>
where
    I: Iterator<Item = Result<Value, String>> + Send + 'static,
{
    use super::bedrock_adapter::{normalize_converse_response, ConverseDelta, ConverseStream};
    let result = interruptible_streaming_api_call(control, deadlines, notify, move |progress| {
        let mut stream = ConverseStream::default();
        for raw in events {
            let delta = match stream.feed(&raw?)? {
                Some(ConverseDelta::Text(s)) => vec![StreamEvent::Text(s)],
                Some(ConverseDelta::ToolStarted(s)) => vec![StreamEvent::ToolStarted(s)],
                Some(ConverseDelta::Reasoning(_)) | None => vec![],
            };
            if !progress(ReaderUpdate::Progress(delta)) {
                return Err("Converse stream cancelled".into());
            }
        }
        stream.finish(&model)
    })?;
    if control.is_interrupt_requested() {
        return Err("turn interrupted".into());
    }
    normalize_converse_response(&result)
}

/// The reader owns its input until the current response has drained. Each
/// attempt gets a private channel, so a late result can never reach a retry.
pub(crate) fn interruptible_streaming_api_call(
    control: &super::interrupt_control::InterruptControl,
    (stale, lifetime): (f64, f64),
    notify: &mut dyn FnMut(StreamEvent),
    read: impl FnOnce(&dyn Fn(ReaderUpdate) -> bool) -> Result<Value, String> + Send + 'static,
) -> Result<Value, String> {
    use super::chat_completion_stream_monitor::{MonitorEvent, StreamingWaitMonitor};
    use std::{
        sync::mpsc::{sync_channel, RecvTimeoutError},
        time::{Duration, Instant},
    };
    enum Event {
        Ready(std::sync::mpsc::SyncSender<()>),
        Update(ReaderUpdate),
        Complete(Result<Value, String>),
    }
    if control.is_interrupt_requested() {
        return Err("turn interrupted".into());
    }
    let start = Instant::now();
    let mut monitor = StreamingWaitMonitor::stdio(stale, lifetime);
    let mut line = WaitLine {
        notify,
        visible: false,
    };
    let (tx, rx) = sync_channel(1);
    std::thread::Builder::new()
        .name("chat-input".into())
        .spawn(move || {
            // The caller checks cancellation again once the reader is ready.
            // A delayed worker cannot dispatch after the caller has returned.
            let (permit, ready) = sync_channel(1);
            if tx.send((start.elapsed(), Event::Ready(permit))).is_err() || ready.recv().is_err() {
                return;
            }
            let progress = |events| tx.send((start.elapsed(), Event::Update(events))).is_ok();
            let result = read(&progress);
            let _ = tx.send((start.elapsed(), Event::Complete(result)));
        })
        .map_err(|e| e.to_string())?;
    loop {
        let (at, event) = match rx.recv_timeout(Duration::from_millis(50)) {
            Ok((at, event)) => (at, Some(event)),
            Err(RecvTimeoutError::Timeout) => (start.elapsed(), None),
            Err(RecvTimeoutError::Disconnected) => return Err("response reader stopped".into()),
        };
        let now = at.as_secs_f64();
        for signal in monitor.poll(now, control.is_interrupt_requested()) {
            if let MonitorEvent::Notice(text) = &signal {
                if event.is_none() {
                    line.update(text);
                }
            }
            if let MonitorEvent::Cancel { reason, .. } = signal {
                return Err(match reason {
                    "interrupt_abort" => "turn interrupted".into(),
                    "stream_max_lifetime_kill" => {
                        super::stream_max_lifetime::StreamLifetimeExceeded {
                            elapsed: now,
                            cap: lifetime,
                        }
                        .to_string()
                    }
                    _ => "response timed out waiting for model progress".into(),
                });
            }
        }
        match event {
            Some(Event::Ready(permit)) => permit.send(()).map_err(|_| "response reader stopped")?,
            Some(Event::Complete(result)) => return result,
            Some(Event::Update(ReaderUpdate::Runaway)) => return Err(REPETITION_ERROR.into()),
            Some(Event::Update(ReaderUpdate::Reading(chunk))) => {
                if let Some(text) = monitor.accept_reading(now, &chunk) {
                    line.update(&text)
                }
            }
            Some(Event::Update(ReaderUpdate::Progress(events))) => {
                line.update("");
                monitor.accept(monitor.attempt(), now, &Value::Null, true);
                for event in events {
                    if control.is_interrupt_requested() {
                        return Err("turn interrupted".into());
                    }
                    (line.notify)(event);
                }
            }
            None => {}
        }
    }
}

fn status(v: &Value) -> Option<u16> {
    if let Some(n) = v.as_u64().filter(|n| (100..600).contains(n)) {
        return Some(n as u16);
    }
    v.as_str()?
        .split(|c: char| !c.is_alphanumeric() && c != '_')
        .filter(|s| s.len() == 3)
        .filter_map(|s| s.parse::<u16>().ok())
        .find(|n| (100..600).contains(n))
}
fn payload_status(p: &Value) -> Option<u16> {
    let payload = wire_inputs::Payload(p);
    let keys = ["status_code", "status", "http_status"];
    keys.iter()
        .find_map(|&k| status(&p[k]))
        .or_else(|| keys.iter().find_map(|&k| status(&payload.error()[k])))
        .or_else(|| status(&payload.error()["code"]))
        .or_else(|| status(payload.code()))
}
/// Check only the new line suffix of a pending control block. Long JSON
/// payloads can arrive one character at a time.
#[derive(Default)]
pub(crate) struct ControlPrefix {
    offset: usize,
    in_value: bool,
}
impl ControlPrefix {
    pub(crate) fn pending(&mut self, text: &str) -> bool {
        const FIELDS: [&str; 4] = ["event", "data", "id", "retry"];
        let mut rest = &text[self.offset..];
        if self.offset == 0 {
            rest = rest.trim_start();
            if rest.is_empty() {
                return false;
            }
            self.offset = text.len() - rest.len();
        }
        loop {
            let line = rest.split(['\r', '\n']).next().unwrap_or_default();
            let complete = line.len() < rest.len();
            if !self.in_value && !line.is_empty() && !line.starts_with(':') {
                if let Some((key, _)) = line.split_once(':') {
                    if !FIELDS.iter().any(|f| f.eq_ignore_ascii_case(key.trim())) {
                        return false;
                    }
                } else {
                    return !complete
                        && FIELDS.iter().any(|f| {
                            f.get(..line.trim().len())
                                .is_some_and(|s| s.eq_ignore_ascii_case(line.trim()))
                        });
                }
            }
            if !complete {
                self.in_value |= !line.is_empty();
                self.offset = text.len();
                return true;
            }
            self.in_value = false;
            rest = &rest[line.len() + 1..];
            self.offset = text.len() - rest.len();
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum StreamRepair {
    #[default]
    None,
    OmitUsage,
    NonStreaming,
}

/// A gateway may return an opaque 5xx only on its streaming endpoint.
/// Never change channel on a local router that needs streams for cancellation.
pub(crate) fn may_probe_stream_error(
    status: Option<u16>,
    request: &Value,
    options: &Value,
) -> bool {
    matches!(status, Some(500..=599))
        && request["stream"] == true
        && options["_managed_llamacpp"] != true
        && !super::chat_completion_local::streams_llamacpp(options, None)
        && matches!(
            options["api_mode"].as_str().unwrap_or_default(),
            "" | "chat_completions"
        )
}

fn unknown_field(msg: &str) -> bool {
    [
        "extra",
        "not supported",
        "unrecognized",
        "unexpected",
        "unknown",
    ]
    .iter()
    .any(|word| msg.contains(word))
}

/// Inspect just the diagnostic and field location. A validation error can
/// echo the complete prompt in "input", including unrelated parameter names.
pub fn rejects_stream_options(status: Option<u16>, body: &Value, message: &str) -> bool {
    if !matches!(status, Some(400 | 422)) {
        return false;
    }
    let rejects = |error: &Value, text: &str| {
        let mut named = error["param"] == "stream_options"
            || error["loc"]
                .as_array()
                .is_some_and(|items| items.iter().any(|v| v == "stream_options"));
        let mut unknown = false;
        for field in [
            Some(text),
            error["message"].as_str(),
            error["msg"].as_str(),
            error["type"].as_str(),
            error["code"].as_str(),
            error["detail"].as_str(),
            error.as_str(),
        ]
        .into_iter()
        .flatten()
        {
            let lower = field.to_ascii_lowercase();
            named |= lower.contains("stream_options");
            unknown |= unknown_field(&lower);
        }
        named && unknown
    };
    [body, &body["error"]].into_iter().any(|error| {
        rejects(error, message)
            || error["detail"]
                .as_array()
                .is_some_and(|items| items.iter().any(|item| rejects(item, "")))
    })
}

pub(crate) fn stream_repair(
    status: Option<u16>,
    body: &Value,
    message: &str,
    request: &Value,
    options: &Value,
) -> StreamRepair {
    if request["stream"] != true || !matches!(status, None | Some(400 | 422)) {
        return StreamRepair::None;
    }
    if rejects_stream_options(status, body, message) {
        return if request["stream_options"].is_object() {
            StreamRepair::OmitUsage
        } else {
            StreamRepair::None
        };
    }
    let msg = message.to_ascii_lowercase();
    if msg.contains("stream_options")
        || super::chat_completion_local::streams_llamacpp(options, None)
        || options["_managed_llamacpp"] == true
    {
        return StreamRepair::None;
    }
    let bad_order = options["api_mode"] == "anthropic_messages"
        && options["provider"] != "bedrock"
        && msg.contains("unexpected event order");
    if bad_order
        || (msg.contains("stream") && msg.contains("not supported"))
        || body["error"]["code"] == "provider_stream_empty_frame"
        || body["code"] == "provider_stream_empty_frame"
    {
        return StreamRepair::NonStreaming;
    }
    StreamRepair::None
}

pub fn parse_provider_sse_events(text: &str) -> Vec<Value> {
    let mut events = Vec::new();
    let mut event = Value::Null;
    let mut comments = Vec::<Value>::new();
    let mut data = Vec::new();
    let mut fields = json!({});
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    for line in text.split('\n').chain(std::iter::once("")) {
        if line.is_empty() {
            if !event.is_null() || !comments.is_empty() || !data.is_empty() || fields != json!({}) {
                let code = comments.iter().find_map(status).or_else(|| {
                    ["status", "status_code", "http_status"]
                        .iter()
                        .find_map(|&k| status(&fields[k]))
                });
                events.push(json!({"event":event,"data":data.join("\n"),"comments":comments,"fields":fields,"status_code":code}));
                event = Value::Null;
                data.clear();
                comments.clear();
                fields = json!({});
            }
        } else if let Some(s) = line.strip_prefix(':') {
            comments.push(s.trim().into());
        } else if let Some((key, v)) = line.split_once(':') {
            let value = v.strip_prefix(' ').unwrap_or(v);
            match key.trim().to_lowercase().as_str() {
                "event" => event = value.trim().into(),
                "data" => data.push(value),
                k => fields[k] = value.into(),
            }
        } else {
            fields[line.trim().to_lowercase()] = "".into();
        }
    }
    events
}
#[derive(Debug, Clone)]
pub struct ProviderStreamError {
    pub status_code: Option<u16>,
    pub body: Value,
    pub raw_text: String,
}
fn error_body(p: &Value, code: Option<u16>) -> Value {
    let payload = wire_inputs::Payload(p);
    if payload.error().is_object() {
        return p.clone();
    }
    let text = |v: &Value| {
        crate::native::json_truthy(v).then(|| match v {
            Value::String(s) => s.clone(),
            _ => v.to_string(),
        })
    };
    let aliases = alternatives::Payload(p);
    let code = text(aliases.code_or_error_code_or_type()).unwrap_or_else(|| {
        code.map_or_else(|| "provider_stream_error".into(), |n| format!("HTTP_{n}"))
    });
    let msg = text(aliases.message_or_error_description_or_error())
        .unwrap_or_else(|| "Provider stream returned an error event.".into());
    let mut err = json!({"message":msg,"code":code});
    for k in ["request_id", "param", "type"] {
        if crate::native::json_truthy(&p[k]) {
            err[k] = p[k].clone();
        }
    }
    json!({"error":err})
}
const PROVIDER_STREAM_ERROR_TEXT_LIMIT: usize = 4096;

/// Convert a rejected SSE data field to a bounded diagnostic. Redaction
/// must precede truncation so a split credential cannot escape masking.
pub fn provider_stream_decode_error(data: &str) -> ProviderStreamError {
    let data = data.trim();
    if data.is_empty() {
        return ProviderStreamError::invalid(
            "provider_stream_empty_frame",
            "Provider stream returned an empty SSE data frame (keepalive with no payload).",
        );
    }
    let safe: String = super::redact::diagnostic(data)
        .chars()
        .take(PROVIDER_STREAM_ERROR_TEXT_LIMIT)
        .collect();
    let message = if safe.is_empty() {
        "Provider stream returned non-JSON SSE data."
    } else {
        &safe
    };
    let mut error = ProviderStreamError::invalid("provider_stream_non_json_data", message);
    error.raw_text = safe;
    error
}

pub fn provider_stream_error_from_text(
    text: &str,
    finish: Option<&str>,
) -> Option<ProviderStreamError> {
    if text.trim().is_empty()
        || !matches!(
            finish.unwrap_or_default().to_lowercase().as_str(),
            "error" | "error_finish"
        )
    {
        return None;
    }
    let error = |p: &Value, code| ProviderStreamError {
        status_code: code,
        body: error_body(p, code),
        raw_text: super::redact::diagnostic(text)
            .chars()
            .take(PROVIDER_STREAM_ERROR_TEXT_LIMIT)
            .collect(),
    };
    for event in parse_provider_sse_events(text) {
        let event = wire_inputs::Event(&event);
        let data = event.data().as_str().unwrap_or_default();
        let parsed = serde_json::from_str::<Value>(data);
        let malformed = parsed.is_err();
        let p = parsed.unwrap_or(Value::Null);
        let payload = wire_inputs::Payload(&p);
        let code = status(event.status_code()).or_else(|| payload_status(&p));
        if code.is_some_and(|n| n >= 400)
            || normalized::Event(event.0).event_strip_lower().as_deref() == Some("error")
            || payload.error().is_string()
            || payload.error().is_object()
            || (!payload.message().is_null()
                && (!payload.code().is_null() || !payload.error_code().is_null() || code.is_some()))
        {
            if !data.trim().is_empty() && malformed {
                let mut failure = provider_stream_decode_error(data);
                failure.status_code = code;
                return Some(failure);
            }
            return Some(error(&p, code));
        }
    }
    let p = serde_json::from_str::<Value>(text).unwrap_or(Value::Null);
    Some(error(&p, payload_status(&p)))
}
#[derive(Default)]
pub struct ChatStream {
    pub text: String,
    pub reasoning: String,
    pub model: String,
    pub id: String,
    pub usage: Value,
    pub finish_reason: Option<String>,
    pub tools: ToolCallAccumulator,
    pub provider: Option<String>,
    pub refusal: String,
    pub reasoning_details: Vec<Value>,
    pub carriers: super::reasoning_carriers::StreamCarriers,
    reasoning_promotion_veto: bool,
    failure: Option<ProviderStreamError>,
    content_watch: RunawayStreamWatch,
    reasoning_watch: RunawayStreamWatch,
    detail_watch: RunawayStreamWatch,
    runaway: bool,
}

pub const PARTIAL_STREAM_STUB_ID: &str = "partial-stream-stub";

impl ProviderStreamError {
    fn from_payload(payload: &Value) -> Self {
        let status_code = payload_status(payload);
        Self {
            status_code,
            body: error_body(payload, status_code),
            raw_text: String::new(),
        }
    }
    fn invalid(code: &str, message: &str) -> Self {
        Self::from_payload(&json!({"code":code,"message":message}))
    }
}

impl ChatStream {
    pub(crate) fn runaway(&self) -> bool {
        self.runaway
    }

    pub fn failure(&self) -> Option<&ProviderStreamError> {
        self.failure.as_ref()
    }

    /// A terminal provider error invalidates even previously assembled calls.
    pub fn feed(&mut self, chunk: &Value) -> Vec<String> {
        use super::reasoning_carriers::{field, route_google_thought};
        use super::reasoning_summaries::{
            append_streamed_reasoning_detail, separate_glued_reasoning_blocks,
            streamed_reasoning_detail_text,
        };
        if self.failure.is_some() {
            return vec![];
        }
        let string = |k: &str| chunk[k].as_str().filter(|v| !v.is_empty());
        if self.id.is_empty() {
            if let Some(v) = string("id") {
                self.id = v.into();
            }
        }
        if self.provider.is_none() {
            self.provider = string("provider").map(String::from);
        }
        if let Some(m) = string("model") {
            self.model = m.into();
        }
        let usage = &chunk["usage"];
        if usage.as_object().is_some_and(|m| !m.is_empty())
            && (self.usage.is_null() || super::usage_pricing::has_chat_usage_counts(usage))
        {
            self.usage = usage.clone();
        }
        if !chunk["error"].is_null() {
            self.failure = Some(ProviderStreamError::from_payload(chunk));
            return vec![];
        }
        if !chunk["error_type"].is_null() || !chunk["error_message"].is_null() {
            let code = chunk
                .get("error_type")
                .filter(|v| !v.is_null() && *v != "")
                .cloned()
                .unwrap_or_else(|| "provider_in_stream_error".into());
            self.failure = Some(ProviderStreamError::from_payload(
                &json!({"code":code,"message":chunk["error_message"]}),
            ));
            return vec![];
        }
        if !chunk.is_object() || (!chunk["choices"].is_null() && !chunk["choices"].is_array()) {
            self.failure = Some(ProviderStreamError::invalid(
                "invalid_chunk",
                "Malformed chat stream chunk.",
            ));
            return vec![];
        }
        let choice = &chunk["choices"][0];
        if choice.is_null() {
            return vec![];
        }
        let delta = &choice["delta"];
        // Never accept another delta after a terminal choice. Usage-only
        // frames have no choices and were already handled above.
        if self.finish_reason.is_some()
            || !choice.is_object()
            || (!delta.is_null() && !delta.is_object())
            || (!delta["role"].is_null() && delta["role"] != "assistant")
            || !delta["function_call"].is_null()
            || (!delta["tool_calls"].is_null() && !delta["tool_calls"].is_array())
        {
            self.failure = Some(ProviderStreamError::invalid(
                "invalid_delta",
                "Unexpected chat stream delta.",
            ));
            return vec![];
        }
        if let Some(f) = choice["finish_reason"].as_str().filter(|s| !s.is_empty()) {
            self.finish_reason = Some(super::message_sanitization::normalize_finish_reason(f));
        }
        let reasoning = ["reasoning_content", "reasoning"]
            .into_iter()
            .find_map(|key| field(delta, key).as_str().filter(|v| !v.is_empty()))
            .map(String::from);
        self.reasoning_promotion_veto |= super::reasoning_carriers::is_google_thought_delta(delta)
            || super::reasoning_carriers::has_signed_content(&delta["content"]);
        let reasoning = reasoning.or_else(|| {
            let typed = super::reasoning_carriers::typed_block_reasoning(&delta["content"], false);
            (!typed.is_empty()).then_some(typed)
        });
        let (text, reasoning) = route_google_thought(delta, &delta["content"], reasoning);
        let reasoning = self
            .carriers
            .feed(delta, reasoning)
            .map(|r| separate_glued_reasoning_blocks(&self.reasoning, &r))
            .unwrap_or_default();
        let details = field(delta, "reasoning_details")
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        // Count each readable delta once, before merging it into the replay
        // blocks. A provider can mirror reasoning in both representations.
        let detail: String = details.iter().map(streamed_reasoning_detail_text).collect();
        let detail = separate_glued_reasoning_blocks(self.detail_watch.tail(), &detail);
        if self.reasoning_watch.feed(&reasoning)
            || self.detail_watch.feed(&detail)
            || self.content_watch.feed(&text)
        {
            self.runaway = true;
            self.failure = Some(ProviderStreamError::invalid(
                "runaway_repetition",
                REPETITION_ERROR,
            ));
            return vec![];
        }
        self.text.push_str(&text);
        self.reasoning.push_str(&reasoning);
        if let Some(r) = field(delta, "refusal").as_str() {
            self.refusal.push_str(r);
        }
        for detail in details {
            append_streamed_reasoning_detail(&mut self.reasoning_details, detail);
        }
        let mut started = vec![];
        for tc in delta["tool_calls"].as_array().into_iter().flatten() {
            if !tc.is_object()
                || (!tc["index"].is_null() && tc["index"].as_u64().is_none_or(|i| i >= 32))
                || (!tc["type"].is_null() && tc["type"] != "function")
                || (!tc["function"].is_null() && !tc["function"].is_object())
                || ["name", "arguments"]
                    .iter()
                    .any(|&k| !tc["function"][k].is_null() && !tc["function"][k].is_string())
            {
                self.failure = Some(ProviderStreamError::invalid(
                    "invalid_tool_delta",
                    "Invalid tool call fragment.",
                ));
                return vec![];
            }
            if let Some(name) = self.tools.feed(tc) {
                started.push(name);
            }
        }
        started
    }

    /// Keep partial text for recovery but never return a subset of a tool batch.
    pub fn finish(mut self) -> Result<Value, ProviderStreamError> {
        if let Some(err) = self.failure {
            return Err(err);
        }
        if let Some(err) =
            provider_stream_error_from_text(&self.text, self.finish_reason.as_deref())
        {
            return Err(err);
        }
        let rows = self.tools.materialize();
        let no_finish = self.finish_reason.is_none();
        let has_text = !self.text.is_empty() || !self.reasoning.is_empty();
        if no_finish && !has_text && self.refusal.is_empty() && rows.is_empty() {
            return Err(ProviderStreamError::invalid(
                "empty_stream",
                "No content or finish reason in stream.",
            ));
        }
        let incomplete = !rows.is_empty()
            && (!matches!(self.finish_reason.as_deref(), Some("tool_calls" | "stop"))
                || !self.refusal.is_empty()
                || rows.values().any(|call| {
                    let f = &call["function"];
                    f["name"].as_str().is_none_or(|s| s.trim().is_empty())
                        || !f["arguments"].as_str().is_some_and(|s| {
                            serde_json::from_str::<Value>(s).is_ok_and(|v| v.is_object())
                        })
                }));
        let clean_eof = no_finish
            && (incomplete
                || (has_text && !super::usage_pricing::has_chat_usage_counts(&self.usage)));
        let mut calls = vec![];
        let mut dropped = vec![];
        for call in rows.values() {
            if incomplete {
                dropped.push(
                    call["function"]["name"]
                        .as_str()
                        .filter(|n| !n.is_empty())
                        .unwrap_or("?"),
                );
            } else {
                let mut entry = call.clone();
                if let Some(sig) = call["thought_signature"].as_str() {
                    entry["function"]["thought_signature"] = sig.into();
                }
                calls.push(entry);
            }
        }
        let finish = if self.finish_reason.as_deref().is_some_and(|s| {
            s.trim()
                .eq_ignore_ascii_case(super::turn_response_check::REASONING_DEADLINE_EXCEEDED)
        }) {
            super::turn_response_check::REASONING_DEADLINE_EXCEEDED
        } else if incomplete || clean_eof {
            "length"
        } else {
            self.finish_reason.as_deref().unwrap_or("stop")
        };
        let mut message = json!({"role":"assistant","content":(!self.text.is_empty()).then_some(self.text),
            "reasoning_content":(!self.reasoning.is_empty()).then_some(self.reasoning),
            "refusal":(!self.refusal.is_empty()).then_some(self.refusal),
            "tool_calls":(!calls.is_empty()).then_some(calls)});
        if self.reasoning_promotion_veto {
            message["reasoning_promotion_veto"] = true.into();
        }
        if !self.reasoning_details.is_empty() {
            message["reasoning_details"] = self.reasoning_details.into();
        }
        let mut response = json!({"model":self.model,"id":if clean_eof{PARTIAL_STREAM_STUB_ID}else{&self.id},
            "usage":self.usage,"provider":self.provider,"_clean_eof":clean_eof,
            "_dropped_tool_names":(!dropped.is_empty()).then_some(dropped),
            "choices":[{"index":0,"message":message,"finish_reason":finish}]});
        if super::transports::chat_completions::is_router_timeout_shim(&response) {
            return Err(ProviderStreamError::invalid(
                "router_timeout",
                "Provider connection timed out.",
            ));
        }
        if incomplete
            && self.finish_reason.as_deref() == Some("length")
            && response["choices"][0]["message"]["refusal"].is_null()
        {
            response["_length_limited_batch"] = Value::Bool(true);
        }
        self.carriers.apply(&mut response);
        Ok(response)
    }
}

pub fn validated_openrouter_provider_sort(raw: &Value) -> Option<String> {
    let s = raw.as_str()?.trim().to_ascii_lowercase();
    matches!(s.as_str(), "throughput" | "latency" | "price").then_some(s)
}

/// Build an allowlisted routing object for the current destination. An explicit
/// empty list in a model overlay clears that pin instead of restoring it.
pub fn provider_preferences_for_agent(options: &Value, model: &str) -> Value {
    let flat = &options["config"]["provider_routing"];
    let overlay =
        crate::amateras_constants::resolve_per_model_provider_routing(model, &flat["models"]);
    let mut prefs = json!({});
    for (key, arg) in [
        ("only", "providers_allowed"),
        ("ignore", "providers_ignored"),
        ("order", "providers_order"),
        ("sort", "provider_sort"),
        ("require_parameters", "provider_require_parameters"),
        ("data_collection", "provider_data_collection"),
    ] {
        let raw = overlay
            .and_then(|o| o.get(key))
            .or_else(|| options["provider_preferences"].get(key))
            .or_else(|| options.get(arg))
            .unwrap_or(&flat[key]);
        let value = match key {
            "sort" => json!(validated_openrouter_provider_sort(raw)),
            "require_parameters" => json!(raw == true),
            "data_collection" => json!(raw.as_str().filter(|s| matches!(*s, "allow" | "deny"))),
            _ => json!(raw.as_array().filter(|v| v.iter().all(|s| s
                .as_str()
                .is_some_and(|s| !s.trim().is_empty() && !s.chars().any(char::is_control))))),
        };
        if crate::native::json_truthy(&value) {
            prefs[key] = value
        }
    }
    prefs
}

/// Resolve only from a caller-authorized session snapshot. The raw session
/// metadata is not copied into the request.
pub fn prompt_cache_scope_for_agent(options: &Value) -> Option<String> {
    use super::prompt_cache_scope::{resolve_prompt_cache_scope_safe, ScopeInput};
    if let Some(id) = options["cache_scope_id"]
        .as_str()
        .filter(|id| !id.is_empty())
    {
        return Some(id.into());
    }
    let snap = &options["cache_scope"];
    let field = |key: &str| snap[key].as_str().unwrap_or_default();
    let input = ScopeInput {
        session_id: options["session_id"].as_str().unwrap_or_default(),
        platform: options["platform"].as_str(),
        gateway_session_key: field("gateway_session_key"),
        inherited_scope: field("inherited_scope"),
        inherited_conversation_id: field("inherited_conversation_id"),
        persist_disabled: snap["persist_disabled"] == true,
        has_store: snap["has_store"] == true,
        is_fork_child: snap["is_fork_child"].as_bool(),
        row_source: field("row_source"),
        generation: snap["generation"].as_i64(),
        generation_read_failed: snap["generation_read_failed"] == true,
        lineage_root: snap["lineage_root"].as_str(),
        tool_rotation_root: snap["tool_rotation_root"].as_str(),
        provider: options["provider"].as_str().unwrap_or_default(),
        model: options["model"].as_str().unwrap_or_default(),
        base_url: options["base_url"].as_str().unwrap_or_default(),
        compression_count: snap["compression_count"].as_u64().unwrap_or_default(),
        fork_tag: field("fork_tag"),
    };
    resolve_prompt_cache_scope_safe(&input, &options["env"])
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[
        Input::new("AMATERAS_API_TIMEOUT", InputType::Number, Some("1800.0")),
        Input::new(
            "AMATERAS_CODEX_EVENT_STALE_TIMEOUT_SECONDS",
            InputType::Number,
            None,
        ),
        Input::new(
            "AMATERAS_CODEX_HARD_TIMEOUT_SECONDS",
            InputType::Number,
            Some("1500.0"),
        ),
        Input::new(
            "AMATERAS_CODEX_TTFB_DISABLE_ABOVE_TOKENS",
            InputType::Number,
            Some("10000.0"),
        ),
        Input::new(
            "AMATERAS_CODEX_TTFB_MAX_SECONDS",
            InputType::Number,
            Some("0.0"),
        ),
        Input::new("AMATERAS_CODEX_TTFB_STRICT", InputType::Flag, None),
        Input::new(
            "AMATERAS_CODEX_TTFB_TIMEOUT_SECONDS",
            InputType::Number,
            Some("120.0"),
        ),
        Input::new(
            "AMATERAS_LOCAL_STREAM_STALE_TIMEOUT",
            InputType::Number,
            None,
        ),
        Input::new(
            "AMATERAS_STREAM_READ_TIMEOUT",
            InputType::Number,
            Some("120.0"),
        ),
        Input::new("AMATERAS_STREAM_RETRIES", InputType::Integer, Some("2")),
        Input::new("AMATERAS_STREAM_STALE_TIMEOUT", InputType::Number, None),
    ]
};

crate::hermes_cli::config::readers! {
    Cfg {
        agent,
        enabled,
        effort,
    }
    AgentCfg {
        local_stream_stale_timeout,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    pub struct NonStreamWatchdogs {
        stale_timeout: f64,
        codex: bool,
        est_tokens: i64,
        ttfb_enabled: bool,
        ttfb_timeout: f64,
        idle_enabled: bool,
        idle_timeout: f64,
        idle_requires_progress: bool,
        progress_timeout: f64 => 0.0,
    }
}

pub fn resolve_nonstream_watchdogs(
    policy: &crate::run_agent::WaitPolicy<'_>,
    request: &serde_json::Value,
) -> Result<NonStreamWatchdogs, String> {
    let tokens = estimate_request_context_tokens(request);
    let mut stale_timeout = policy.non_stream_stale(request)?;
    let local = super::process_transport::is_local_server(policy.transport);
    let effort = policy.effort_floor();
    let idle_default = effort.max(match tokens {
        100001.. => 180.,
        50001.. => 120.,
        10001.. => 60.,
        _ => 12.,
    });
    let first = policy.seconds("AMATERAS_CODEX_TTFB_TIMEOUT_SECONDS");
    let mut ttfb = first.unwrap_or(120.);
    if policy.codex_responses && !local {
        stale_timeout = bounded_codex_timeout(
            stale_timeout,
            tokens,
            policy
                .seconds("AMATERAS_CODEX_HARD_TIMEOUT_SECONDS")
                .unwrap_or(1500.),
        );
        let strict = policy
            .env
            .get("AMATERAS_CODEX_TTFB_STRICT")
            .is_some_and(|s| {
                matches!(
                    s.trim().to_ascii_lowercase().as_str(),
                    "true" | "yes" | "on" | "1"
                )
            });
        let scale_at = policy
            .seconds("AMATERAS_CODEX_TTFB_DISABLE_ABOVE_TOKENS")
            .unwrap_or(10000.);
        if ttfb > 0. && !strict && scale_at > 0. && tokens as f64 >= scale_at {
            ttfb = ttfb.max(idle_default)
        }
        if let Some(cap) = policy
            .seconds("AMATERAS_CODEX_TTFB_MAX_SECONDS")
            .filter(|v| *v > 0.)
        {
            ttfb = ttfb.min(cap)
        }
    } else if local && first.is_none() {
        ttfb = ttfb.max(policy.timeouts.local_stale(policy.env))
    }
    if policy.codex_responses && ttfb > 0. && first.is_none() {
        ttfb = ttfb.max(effort)
    }
    let idle = policy.seconds("AMATERAS_CODEX_EVENT_STALE_TIMEOUT_SECONDS");
    let idle_timeout = idle.unwrap_or(idle_default);
    let gated = policy.codex_responses
        && !local
        && policy.openai_codex_backend
        && openai_codex_stale_timeout_floor(tokens) > 0.
        && idle.is_none();
    Ok(NonStreamWatchdogs {
        stale_timeout,
        codex: policy.codex_responses,
        est_tokens: tokens as i64,
        ttfb_enabled: policy.codex_responses && ttfb > 0.,
        ttfb_timeout: ttfb,
        idle_enabled: policy.codex_responses && idle_timeout > 0.,
        idle_timeout,
        idle_requires_progress: gated,
        progress_timeout: if gated {
            CODEX_FIRST_PROGRESS_TIMEOUT_SECONDS
        } else {
            0.
        },
    })
}

pub fn check_stale_giveup(streak: usize, limit: i64) -> Result<(), String> {
    if limit > 0 && streak >= limit as usize {
        return Err(format!("Provider unresponsive for {streak} consecutive stale attempts. Switch models or start a new session, then retry."));
    }
    Ok(())
}

pub fn record_interrupted_provider_wait(streak: &mut usize, elapsed: f64, started: bool) -> bool {
    if !started && elapsed >= 30. {
        *streak = streak.saturating_add(1);
        return true;
    }
    false
}

/// Transport failures reported by compatible SDKs as a status-less API
/// exception. An HTTP verdict always takes precedence over these phrases.
pub fn is_sse_connection_error(kind: &str, status: Option<u16>, message: &str) -> bool {
    if status.is_some_and(|s| s != 0) || !matches!(kind, "APIError" | "openai.APIError") {
        return false;
    }
    let message = message.to_ascii_lowercase();
    ORDERED_SSE_CONN_PHRASES.iter().any(|p| message.contains(p))
}

/// Read only visible text from a completed response, never reasoning or calls.
pub fn stream_final_text(response: &Value) -> String {
    use super::reasoning_carriers::{flatten, is_google_thought_delta, refusal_replacement};
    let message = &response["choices"][0]["message"];
    let choice = message.is_object();
    let row = if choice { message } else { response };
    if is_google_thought_delta(row) || refusal_replacement(row).is_some() {
        return String::new();
    }
    if choice && row["content"].is_array() {
        return super::turn_response_intake::coerce_content_text(&row["content"]);
    }
    flatten(&row["content"])
}

pub const ORDERED_SSE_CONN_PHRASES: &[&str] = &[
    "connection lost",
    "connection reset",
    "connection closed",
    "connection terminated",
    "network error",
    "network connection",
    "terminated",
    "peer closed",
    "broken pipe",
    "upstream connect error",
];

crate::native::inputs::fields! {
    Event {
        data || "",
        event || "",
        status_code,
    }
    Payload {
        code,
        error,
        error_code,
        error_description,
        message,
        type_field ["type"],
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Part {
        text,
    }
    Result {
        partial_tool_names || [],
    }
}

pub const STREAM_5XX_PROBE_WINDOW_S: f64 = 60.0;
pub const INTERRUPTED_WAIT_STALE_SECONDS: f64 = 30.0;
pub const DIRECT_API_ACTIVITY_HEARTBEAT_SECONDS: f64 = 15.0;

crate::native::inputs::fields! {
    @module runtime_inputs;
    ApiPayload {
        messages,
        tools,
    }
    Overrides {
        extra_body,
    }
    Raw {
        stream => [],
    }
    RequestOverrides {
        speed,
    }
    Value {
        type_field ["type"],
    }
}

crate::native::inputs::required! {
    ApiKwargs {
        model_id ["modelId"],
    }
    ApiMsg {
        content,
    }
    Current {
        comments,
        data,
        fields,
    }
    DeltasWereSent {
        yes,
    }
    ErrorObj {
        code,
        message,
    }
    FirstDeltaFired {
        done,
    }
    LastChunkTime {
        t,
    }
    Merged {
        require_parameters,
        sort,
    }
    ModelExtra {
        reasoning_content,
    }
    PromptProgress {
        progress,
    }
    ProviderToolInFlight {
        yes,
    }
    Result {
        error,
        partial_tool_names,
        response,
    }
    State {
        cancelled,
        current,
        discarded_bytes,
        discarded_chunks,
    }
    StreamAttemptState {
        cancelled,
        current,
    }
    Tc {
        function,
        id,
        type_field ["type"],
    }
    TcDict {
        function,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    ApiKwargs {
        timeout ["timeout"],
    }
    ApiPayload {
        input ["input"],
        tools ["tools"],
    }
    Body {
        stream_options ["stream_options"],
    }
    ModelExtra {
        reasoning_content ["reasoning_content"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    ApiKwargs {
        model_or_modelid ["model", "modelId"],
    }
    Fb {
        api_mode_or_transport ["api_mode", "transport"],
    }
    Payload {
        code_or_error_code ["code", "error_code"],
        code_or_error_code_or_type ["code", "error_code", "type"],
        message_or_error_description_or_error ["message", "error_description", "error"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    AgentCfg {
        local_stream_stale_timeout,
    }
    ApiMsg {
        content,
        role,
    }
    Cfg {
        agent,
        enabled,
    }
    Diag {
        bytes => 0,
        chunks => 0,
        finish_reason_seen,
        first_chunk_at,
    }
    ErrorObj {
        code,
        message,
    }
    Fb {
        api_mode,
        base_url || "",
        model || "",
        provider || "",
        transport,
    }
    Tc {
        extra_content,
    }
}

crate::native::inputs::edits! {
    AnthropicKwargs {
        setdefault_extra_body insert ["extra_body"] => {},
    }
    ApiKwargs {
        pop_moa_prepared_request remove ["_moa_prepared_request"] => null,
    }
    ApiMsg {
        pop_name remove ["name"] => null,
    }
    ManagedStreamHolder {
        pop_stream remove ["stream"] => null,
    }
    Overrides {
        pop_extra_body remove ["extra_body"] => null,
    }
}

crate::native::inputs::assign! {
    ApiMsg {
        set_content ["content"],
    }
    Current {
        set_event ["event"],
    }
    DeltasWereSent {
        set_yes ["yes"],
    }
    Diag {
        set_bytes ["bytes"],
        set_chunks ["chunks"],
        set_finish_reason_seen ["finish_reason_seen"] => true,
        set_first_chunk_at ["first_chunk_at"],
        set_serving_provider ["serving_provider"],
    }
    FirstDeltaFired {
        set_done ["done"],
    }
    LastChunkTime {
        set_t ["t"],
    }
    ManagedStreamHolder {
        set_stream ["stream"],
    }
    Merged {
        set_require_parameters ["require_parameters"],
        set_sort ["sort"],
    }
    Msg {
        set_reasoning_content ["reasoning_content"],
        set_reasoning_details ["reasoning_details"],
        set_tool_calls ["tool_calls"],
    }
    NormalizedError {
        set_code ["code"],
    }
    Overrides {
        set_extra_body ["extra_body"],
    }
    ProviderToolInFlight {
        set_yes ["yes"] => true,
    }
    Result {
        set_error ["error"],
        set_partial_tool_names ["partial_tool_names"] => [],
        set_response ["response"],
    }
    SummaryKwargs {
        set_moa_prepared_request ["_moa_prepared_request"],
    }
    TcDict {
        set_codex_output_index ["_codex_output_index"],
        set_extra_content ["extra_content"],
    }
}

crate::native::inputs::checks! {
    ApiMsg {
        role_is_tool ["role"] eq => "tool",
    }
    Cfg {
        effort_is_none ["effort"] eq => "none",
        enabled_is_false ["enabled"] eq => false,
    }
    Diag {
        first_chunk_at_is_null ["first_chunk_at"] eq => null,
    }
    ErrorObj {
        has_code ["code"] truthy,
        has_message ["message"] truthy,
    }
    RequestOverrides {
        speed_is_fast ["speed"] eq => "fast",
    }
}

crate::native::inputs::normalized! {
    Cfg {
        effort_strip_lower ["effort"] trim_lower true true => "",
    }
    Event {
        event_strip_lower ["event"] trim_lower true true => "",
    }
    Fb {
        base_url_strip ["base_url"] trim true true => "",
    }
}

#[cfg(test)]
mod chat_recovery_tests {
    use super::*;
    fn feed(s: &mut ChatStream, delta: Value, finish: Option<&str>) -> Vec<String> {
        s.feed(&json!({"choices":[{"delta":delta,"finish_reason":finish}]}))
    }
    #[test]
    fn empty_and_early_eof() {
        assert!(ChatStream::default().finish().is_err());
        for part in [json!({"content":"partial"}), json!({"reasoning":"thought"})] {
            let mut s = ChatStream::default();
            feed(&mut s, part, None);
            let r = s.finish().unwrap();
            assert_eq!(r["id"], "partial-stream-stub");
            assert_eq!(r["_clean_eof"], true);
            assert_eq!(r["choices"][0]["finish_reason"], "length");
            assert!(crate::agent::turn_response_check::assistant_choice(r).is_err());
        }
    }
    #[test]
    fn stable_identity_and_usage() {
        let mut s = ChatStream::default();
        s.feed(&json!({"id":"first","provider":"serving","model":"before","choices":[{"delta":{"content":"ok"}}]}));
        s.feed(&json!({"id":"last","provider":"other","model":"after","choices":[],"usage":{"completion_tokens":2}}));
        s.feed(&json!({"model":"","choices":[],"usage":{}}));
        let r = s.finish().unwrap();
        assert_eq!(r["id"], "first");
        assert_eq!(r["provider"], "serving");
        assert_eq!(r["model"], "after");
        assert_eq!(r["usage"]["completion_tokens"], 2);
        assert_eq!(r["choices"][0]["finish_reason"], "stop");
    }
    #[test]
    fn choices_absent_error_wins() {
        let mut s = ChatStream::default();
        feed(&mut s, json!({"content":"not final"}), None);
        s.feed(&json!({"choices":null,"error_type":"HTTP_STATUS/422","error_message":"invalid request"}));
        feed(&mut s, json!({"content":"ignored"}), Some("stop"));
        let e = s.finish().unwrap_err();
        assert_eq!(e.status_code, Some(422));
        assert_eq!(e.body["error"]["message"], "invalid request");
    }
    #[test]
    fn separate_refusal_and_thought() {
        let mut s = ChatStream::default();
        feed(
            &mut s,
            json!({"content":"hidden","extra_content":{"google":{"thought":true}}}),
            None,
        );
        feed(&mut s, json!({"refusal":"no "}), None);
        feed(
            &mut s,
            json!({"model_extra":{"refusal":"thanks"}}),
            Some("end"),
        );
        let r = s.finish().unwrap();
        let m = &r["choices"][0]["message"];
        assert!(m["content"].is_null());
        assert_eq!(m["reasoning_content"], "hidden");
        assert_eq!(m["refusal"], "no thanks");
        assert_eq!(r["choices"][0]["finish_reason"], "stop");
    }
    #[test]
    fn details_keep_signature_and_opaque_boundaries() {
        let mut s = ChatStream::default();
        feed(
            &mut s,
            json!({"reasoning":"**One**","reasoning_details":[{"type":"reasoning.text","text":"a","index":0}]}),
            None,
        );
        feed(
            &mut s,
            json!({"model_extra":{"reasoning_content":"**Two**","reasoning_details":[{"type":"reasoning.text","text":"b","signature":"sig","index":1},{"type":"reasoning.encrypted","data":"opaque"},{"type":"reasoning.text","text":"c"}]},"content":"answer"}),
            Some("stop"),
        );
        let r = s.finish().unwrap();
        let m = &r["choices"][0]["message"];
        assert_eq!(m["reasoning_content"], "**One**\n\n**Two**");
        assert_eq!(
            m["reasoning_details"],
            json!([{"type":"reasoning.text","text":"ab","index":0,"signature":"sig"},{"type":"reasoning.encrypted","data":"opaque"},{"type":"reasoning.text","text":"c"}])
        );
    }
    #[test]
    fn incomplete_batch_never_runs() {
        for reason in [None, Some("length"), Some("tool_calls")] {
            let mut s = ChatStream::default();
            assert_eq!(
                feed(
                    &mut s,
                    json!({"tool_calls":[{"index":0,"function":{"name":"valid","arguments":"{}"}},{"index":1,"function":{"name":"broken","arguments":"{"}}]}),
                    reason
                ),
                ["valid", "broken"]
            );
            let r = s.finish().unwrap();
            assert!(r["choices"][0]["message"]["tool_calls"].is_null());
            assert_eq!(r["_dropped_tool_names"], json!(["valid", "broken"]));
            assert_eq!(r["_clean_eof"], reason.is_none());
        }
    }
    #[test]
    fn error_events_require_error_finish() {
        let text=": HTTP_STATUS/429\r\nevent: error\r\ndata: {\"error_code\":\"busy\",\r\ndata: \"message\":\"later\"}\r\n\r\n";
        assert!(provider_stream_error_from_text(text, Some("stop")).is_none());
        let e = provider_stream_error_from_text(text, Some("error_finish")).unwrap();
        assert_eq!(e.status_code, Some(429));
        assert_eq!(e.body["error"]["code"], "busy");
    }
}

#[cfg(test)]
mod stream_wait_tests {
    use super::*;
    use crate::agent::interrupt_control::InterruptControl;
    use std::sync::{mpsc, Arc};

    #[test]
    fn timeout_precedence() {
        let opts = json!({"agent":{"stream_max_lifetime":40,"local_stream_stale_timeout":60}});
        assert_eq!(
            local_stream_deadlines(&Value::Null, &Value::Null, |_| None),
            (900., 0.)
        );
        assert_eq!(
            local_stream_deadlines(&Value::Null, &opts, |_| None),
            (60., 60.)
        );
        assert_eq!(
            local_stream_deadlines(&Value::Null, &opts, |k| (k
                == "AMATERAS_LOCAL_STREAM_STALE_TIMEOUT")
                .then(|| "20".into())),
            (20., 40.)
        );
        for v in ["0", "NaN", "inf", "-1", "bad"] {
            assert_eq!(
                local_stream_deadlines(&Value::Null, &opts, |_| Some(v.into())),
                (60., 60.)
            );
        }
        assert_eq!(
            local_stream_deadlines(&json!({"model":"o3"}), &opts, |_| Some("15".into())),
            (600., 600.)
        );
        assert_eq!(
            local_stream_deadlines(&json!({"input":"a".repeat(400004)}), &opts, |_| Some(
                "15".into()
            )),
            (300., 300.)
        );
    }
    #[test]
    fn pre_cancel_does_not_dispatch() {
        let control = InterruptControl::default();
        control.request(None, true, None, None);
        let (tx, rx) = mpsc::channel();
        let result =
            interruptible_streaming_api_call(&control, (10., 0.), &mut |_| {}, move |_| {
                tx.send(()).unwrap();
                Ok(json!("late"))
            });
        assert_eq!(result, Err("turn interrupted".into()));
        assert!(rx.try_recv().is_err());
    }
    #[test]
    fn interrupt_wins_over_completed_answer() {
        let control = Arc::new(InterruptControl::default());
        let stop = control.clone();
        assert_eq!(
            interruptible_streaming_api_call(&control, (10., 0.), &mut |_| {}, move |_| {
                stop.request(None, true, None, None);
                Ok(json!("late"))
            }),
            Err("turn interrupted".into())
        );
    }
}

#[cfg(test)]
mod notice_tests {
    use super::WaitLine;
    #[test]
    fn progress_and_scope_exit_clear_once_only() {
        let mut lines = Vec::new();
        {
            let mut notify = |event| {
                if let super::StreamEvent::Wait(s) = event {
                    lines.push(s)
                }
            };
            let mut line = WaitLine {
                notify: &mut notify,
                visible: false,
            };
            for text in ["", "first", "", "", "next"] {
                line.update(text);
            }
        }
        assert_eq!(lines, ["first", "", "next", ""]);
    }
}

#[cfg(test)]
mod preview_tests {
    use super::{interruptible_streaming_api_call, StreamEvent};
    use crate::agent::interrupt_control::InterruptControl;
    use std::sync::mpsc::channel;

    #[test]
    fn callback_runs_before_completion_and_can_cancel_the_batch() {
        let control = InterruptControl::default();
        let caller = std::thread::current().id();
        let mut received = vec![];
        let (ack, wait) = channel();
        let result = interruptible_streaming_api_call(
            &control,
            (10., 0.),
            &mut |event| {
                assert_eq!(std::thread::current().id(), caller);
                received.push(event);
                control.request(None, true, None, None);
                ack.send(()).unwrap();
            },
            move |progress| {
                assert!(progress(super::ReaderUpdate::Progress(vec![
                    StreamEvent::Text("early".into()),
                    StreamEvent::ToolStarted("late".into())
                ])));
                wait.recv_timeout(std::time::Duration::from_secs(5))
                    .unwrap();
                Ok(serde_json::json!("complete"))
            },
        );
        assert_eq!(result, Err("turn interrupted".into()));
        assert_eq!(received, [StreamEvent::Text("early".into())]);
    }
}

#[cfg(test)]
mod repetition_tests {
    use super::*;
    use crate::agent::repetition_guard::STOP_PATH_MIN_CHARS;

    fn frame(delta: Value) -> Value {
        json!({"choices":[{"delta":delta}]})
    }

    #[test]
    fn cut_each_channel_before_another_tool_can_start() {
        let repeated = "あ".repeat(STOP_PATH_MIN_CHARS);
        for mut delta in [
            json!({"content":repeated}),
            json!({"reasoning_content":repeated}),
            json!({"content":repeated,"extra_content":{"google":{"thought":true}}}),
            json!({"model_extra":{"reasoning":repeated}}),
            json!({"reasoning_details":[{"type":"reasoning.text","text":repeated}]}),
            json!({"model_extra":{"reasoning_details":[{"type":"reasoning.summary","summary":repeated}]}}),
        ] {
            let mut s = ChatStream::default();
            delta["tool_calls"] =
                json!([{"id":"call","function":{"name":"todo_list","arguments":"{}"}}]);
            assert!(s.feed(&frame(delta)).is_empty());
            assert!(s.failure().is_some());
            assert!(s.feed(&frame(json!({"content":"later"}))).is_empty());
            let error = s.finish().unwrap_err();
            assert_eq!(error.body["error"]["code"], "runaway_repetition");
            assert!(error.raw_text.is_empty());
        }
    }

    #[test]
    fn mirrored_short_channels_and_opaque_payloads_do_not_combine() {
        let part = "字".repeat(8000);
        let mut s = ChatStream::default();
        s.feed(&frame(json!({"content":part,"reasoning_content":part,
          "reasoning_details":[{"type":"reasoning.text","text":part},
            {"type":"reasoning.encrypted","data":"x".repeat(32000)}]})));
        s.feed(&json!({"choices":[{"delta":{},"finish_reason":"stop"}]}));
        assert_eq!(
            s.finish().unwrap()["choices"][0]["message"]["content"],
            part
        );
    }

    #[test]
    fn fragmented_details_count_each_delta_once() {
        let mut s = ChatStream::default();
        let chunk = frame(
            json!({"reasoning_details":[{"type":"reasoning.summary","summary":"x".repeat(1000)}]}),
        );
        for _ in 0..15 {
            s.feed(&chunk);
            assert!(s.failure().is_none());
        }
        s.feed(&chunk);
        assert!(s.failure().is_some());
    }
}
