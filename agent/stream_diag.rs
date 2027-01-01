//! Explicit per-turn telemetry. Pass monotonic times to timing methods and Unix seconds to diagnostics.
use serde_json::{json, Value};
use std::collections::{BTreeMap, VecDeque};
use std::fmt::Write;

pub const STREAM_DIAG_HEADERS: &[&str] = &[
    "cf-ray",
    "cf-cache-status",
    "x-openrouter-provider",
    "x-openrouter-model",
    "x-openrouter-id",
    "x-request-id",
    "x-vercel-id",
    "via",
    "server",
    "x-forwarded-for",
];
const TURN_HOPS: &[&str] = &[
    "received",
    "admitted",
    "claimed",
    "inbound",
    "resolved",
    "session_loaded",
    "prepared",
    "worker_start",
    "agent_ready",
    "prompt_start",
    "prompt_built",
    "http_send",
    "headers",
    "first_chunk",
    "first_delta",
];
pub const LARGE_REQUEST_HINT_BYTES: usize = 256 * 1024;

pub fn stream_diag_init(now: f64) -> Value {
    json!({"started_at":now,"first_chunk_at":null,"chunks":0,"bytes":0,"headers":{},
        "http_status":null,"serving_provider":null,"finish_reason_seen":false})
}
pub fn stream_diag_capture_response(diag: &mut Value, response: &Value) {
    if !diag.is_object() || !response.is_object() {
        return;
    }
    diag["http_status"] = response["status_code"].clone();
    let mut headers = json!({});
    if let Some(h) = response["headers"].as_object() {
        for (k, v) in h {
            let name = k.to_ascii_lowercase();
            if !STREAM_DIAG_HEADERS.contains(&name.as_str()) {
                continue;
            }
            if let Some(text) = v.as_str().filter(|s| !s.is_empty()) {
                headers[name.as_str()] = json!(text
                    .chars()
                    .filter(|c| !c.is_control())
                    .take(120)
                    .collect::<String>());
            }
        }
    }
    diag["headers"] = headers;
}

pub fn record_chunk(diag: &mut Value, bytes: usize, finished: bool, now: f64) {
    if !diag.is_object() {
        return;
    }
    if diag["first_chunk_at"].is_null() {
        diag["first_chunk_at"] = json!(now);
    }
    diag["bytes"] = json!(diag["bytes"]
        .as_u64()
        .unwrap_or(0)
        .saturating_add(bytes as u64));
    diag["chunks"] = json!(diag["chunks"].as_u64().unwrap_or(0).saturating_add(1));
    if finished {
        diag["finish_reason_seen"] = json!(true);
    }
}

#[derive(Default, Debug)]
pub struct TurnTrace {
    pub session_id: String,
    pub marks: BTreeMap<String, f64>,
    pub notes: BTreeMap<String, String>,
    pub logged: bool,
    pub sends: u64,
    owner: Option<u64>,
    attempt: u64,
    timing: BTreeMap<String, f64>,
    first_kind: Option<String>,
    start: f64,
}

impl TurnTrace {
    pub fn new(session_id: &str, now: f64) -> Self {
        let mut trace = Self {
            session_id: session_id.into(),
            start: now,
            ..Default::default()
        };
        trace.mark("received", now);
        trace
    }
    pub fn bind_turn_trace(&mut self, owner: u64) -> bool {
        *self.owner.get_or_insert(owner) == owner
    }
    pub fn mark(&mut self, hop: &str, now: f64) {
        self.marks.entry(hop.into()).or_insert(now);
    }
    pub fn span(&mut self, name: &str, start: f64, end: f64) {
        self.notes.insert(
            format!("{name}_ms"),
            format!("{:.0}", (end - start) * 1000.0),
        );
    }
    pub fn line(&self) -> String {
        let mut line = format!(
            "session={}",
            if self.session_id.is_empty() {
                "-"
            } else {
                self.session_id.as_str()
            }
        );
        for &hop in TURN_HOPS {
            if let Some(t) = self.marks.get(hop) {
                let _ = write!(line, " {hop}={:.0}", (t - self.start) * 1000.0);
            }
        }
        line.push_str(" (ms since received)");
        for (key, value) in &self.notes {
            let _ = write!(line, " {key}={value}");
        }
        if let (Some(a), Some(b)) = (
            self.marks.get("prompt_start"),
            self.marks.get("prompt_built"),
        ) {
            let _ = write!(line, " prompt_build_ms={:.0}", (b - a) * 1000.0);
        }
        if self.sends > 1 {
            let _ = write!(line, " sends={}", self.sends);
        }
        line
    }
    pub fn api_timing_start(&mut self, now: f64) -> u64 {
        if !self.logged {
            self.sends = self.sends.saturating_add(1);
        }
        self.attempt = self.attempt.wrapping_add(1);
        self.timing.clear();
        self.first_kind = None;
        self.timing.insert("send".into(), now);
        self.attempt
    }
    pub fn api_timing_mark(&mut self, attempt: u64, hop: &str, now: f64) {
        if attempt == self.attempt {
            self.timing.entry(hop.into()).or_insert(now);
        }
    }
    pub fn api_timing_field(&self) -> String {
        let Some(sent) = self.timing.get("send") else {
            return String::new();
        };
        let mut line = String::new();
        for (field, hop) in [
            ("hdr", "headers"),
            ("ttfb", "first_chunk"),
            ("ttft", "first_delta"),
        ] {
            if let Some(t) = self.timing.get(hop) {
                let _ = write!(line, " {field}={:.2}s", (t - sent).max(0.0));
            }
        }
        if let Some(kind) = &self.first_kind {
            let _ = write!(line, " first={kind}");
        }
        line
    }
    pub fn note_first_output(&mut self, attempt: u64, kind: &str, now: f64) -> Option<String> {
        if attempt != self.attempt {
            return None;
        }
        if !self.timing.is_empty() && !self.timing.contains_key("first_delta") {
            self.api_timing_mark(attempt, "first_delta", now);
            self.first_kind = Some(kind.into());
        }
        if self.logged {
            return None;
        }
        self.logged = true;
        for (hop, key) in [
            ("http_send", "send"),
            ("headers", "headers"),
            ("first_chunk", "first_chunk"),
            ("first_delta", "first_delta"),
        ] {
            if let Some(&at) = self.timing.get(key) {
                self.mark(hop, at);
            }
        }
        self.mark("first_delta", now);
        self.notes.insert(
            "first_output".into(),
            self.first_kind.as_deref().unwrap_or(kind).into(),
        );
        Some(self.line())
    }
    pub fn note_replayed_tool(&mut self, attempt: u64, calls: &Value, now: f64) -> Option<String> {
        if has_kept_tool_call(calls) {
            self.note_first_output(attempt, "tool", now)
        } else {
            None
        }
    }
    pub fn note_refusal(
        &mut self,
        attempt: u64,
        stop: Option<&str>,
        response: &Value,
        now: f64,
    ) -> Option<String> {
        let stop = stop.or_else(|| response["choices"][0]["finish_reason"].as_str());
        if matches!(
            stop,
            Some("refusal" | "content_filter" | "content_filtered" | "guardrail_intervened")
        ) {
            self.note_first_output(attempt, "refusal", now)
        } else {
            None
        }
    }
}

pub fn has_kept_tool_call(calls: &Value) -> bool {
    calls
        .as_array()
        .is_some_and(|a| a.iter().any(|v| !v["function"]["name"].is_null()))
}

#[derive(Default)]
pub struct ParkedTraces(VecDeque<(String, TurnTrace)>);
impl ParkedTraces {
    pub fn park_turn_trace(&mut self, key: String, trace: TurnTrace) {
        if let Some((_, prior)) = self.0.iter_mut().find(|(k, _)| *k == key) {
            *prior = trace;
            return;
        }
        if self.0.len() >= 512 {
            self.0.pop_front();
        }
        self.0.push_back((key, trace));
    }
    pub fn claimed_turn_trace(&mut self, key: &str, session: &str, now: f64) -> TurnTrace {
        let mut trace = self
            .0
            .iter()
            .position(|(k, _)| k == key)
            .and_then(|i| self.0.remove(i))
            .map(|(_, trace)| trace)
            .unwrap_or_else(|| TurnTrace::new(session, now));
        trace.mark("claimed", now);
        trace
    }
}

fn chain(error: &Value) -> impl Iterator<Item = &Value> {
    std::iter::successors(Some(error), |node| {
        node.get("cause")
            .filter(|v| !v.is_null())
            .or_else(|| node.get("context").filter(|v| !v.is_null()))
    })
}
fn clip(text: &str, n: usize) -> String {
    let mut s = text.chars().take(n).collect::<String>();
    if s.len() < text.len() {
        s.push('…');
    }
    s
}
pub fn flatten_exception_chain(error: &Value) -> String {
    chain(error)
        .take(4)
        .map(|e| {
            let kind = e["type"].as_str().unwrap_or("Error");
            let msg = e["message"]
                .as_str()
                .unwrap_or("")
                .trim()
                .replace(['\r', '\n'], " ");
            if msg.is_empty() {
                kind.into()
            } else {
                format!("{kind}({})", clip(&msg, 140))
            }
        })
        .collect::<Vec<_>>()
        .join(" <- ")
}

pub fn connect_exhausted_notice(error: &Value, attempts: u32, base_url: &str) -> String {
    let plural = if attempts == 1 { "" } else { "s" };
    if error["type"] == "StreamLifetimeExceeded" {
        return format!(
            "❌ {} ({attempts} attempt{plural})",
            error["message"]
                .as_str()
                .unwrap_or("Stream lifetime exceeded")
        );
    }
    let request = chain(error)
        .take(8)
        .find_map(|v| v.get("request").filter(|r| r.is_object()));
    let url = request.and_then(|r| r["url"].as_str()).unwrap_or(base_url);
    let host = url
        .split_once("://")
        .and_then(|(_, s)| s.split(['/', '?', '#']).next())
        .and_then(|s| s.rsplit('@').next())
        .and_then(|s| {
            if s.starts_with('[') {
                s.split(']').next()?.strip_prefix('[')
            } else {
                s.split(':').next()
            }
        })
        .filter(|s| {
            !s.is_empty()
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b".-:".contains(&b))
        })
        .unwrap_or("the endpoint");
    let mut line = format!("❌ Could not open a stream to {host} after {attempts} attempt{plural}");
    if let Some(size) = request.and_then(|v| {
        v["content"]
            .as_str()
            .map(str::len)
            .or_else(|| v["content"].as_array().map(Vec::len))
    }) {
        let _ = write!(line, " (request {:.0} KB)", (size as f64 / 1024.0).max(1.0));
        if size >= LARGE_REQUEST_HINT_BYTES {
            line.push_str(
                "; the endpoint or a proxy in front of it may reject requests this large.",
            );
            return line;
        }
    }
    line.push_str("; the endpoint looks unreachable — try again in a moment.");
    line
}
pub fn buffer_connect_exhausted_notice(buffer: &mut Vec<String>, notice: String) {
    if !buffer.contains(&notice) {
        buffer.push(notice);
    }
}

/// Pass pre-redacted errors and the diagnostic record built by stream_diag_init.
pub fn emit_stream_drop(
    provider: &str,
    error: &Value,
    attempt: u32,
    max_attempts: u32,
    mid_tool_call: bool,
    diag: &Value,
    now: f64,
) -> Value {
    let kind = if mid_tool_call {
        "drop mid tool-call"
    } else {
        "drop"
    };
    let class = error["type"].as_str().unwrap_or("Error");
    let start = diag["started_at"].as_f64().unwrap_or(now);
    let elapsed = (now - start).max(0.0);
    let ttfb = diag["first_chunk_at"]
        .as_f64()
        .map(|v| (v - start).max(0.0));
    json!({"kind":kind,"provider":provider,"attempt":attempt,"max_attempts":max_attempts,"mid_tool_call":mid_tool_call,
        "error_type":class,"error":clip(error["message"].as_str().unwrap_or(""),240),"chain":flatten_exception_chain(error),
        "elapsed":elapsed,"ttfb":ttfb,"diag":diag,
        "status":format!("⚠️ {provider} stream {kind} ({class}) after {elapsed:.1}s — attempt {attempt}/{max_attempts} dropped, reconnecting"),
        "activity":format!("stream retry {attempt}/{max_attempts} after {class}")})
}

pub const PARKED_MAX: usize = 512;

crate::native::inputs::required! {
    Diag {
        serving_provider,
    }
    Marks {
        prompt_built,
        prompt_start,
    }
    Timing {
        first_delta,
        first_kind,
        send,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Marks {
        prompt_built ["prompt_built"],
        prompt_start ["prompt_start"],
    }
    Timing {
        first_delta ["first_delta"],
        first_kind ["first_kind"],
        send ["send"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Diag {
        bytes || 0,
        chunks || 0,
        finish_reason_seen,
        first_chunk_at,
        http_status,
        serving_provider,
        started_at,
    }
}

crate::native::inputs::assign! {
    Diag {
        set_http_status ["http_status"],
    }
    Notes {
        set_prompt_build_ms ["prompt_build_ms"],
    }
}

crate::native::inputs::checks! {
    Diag {
        has_finish_reason_seen ["finish_reason_seen"] truthy,
        has_serving_provider ["serving_provider"] truthy,
        http_status_is_not_null ["http_status"] ne => null,
    }
}
