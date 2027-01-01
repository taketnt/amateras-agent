//! Turn-local repetition guard and bounded compaction decisions.
//! Host operations are explicit. A failed pass cannot replace the live transcript.
use super::super::conversation_compression_deadline::request_fits_with_output_reserve;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{HashSet, VecDeque};

pub const PAUSE_STRIKES: usize = 2;
pub const MAX_FINGERPRINTS: usize = 32768;
pub const MIN_LINE_CHARS: usize = 8;
pub const NOVEL_MIN_CHARS: usize = 64;

fn mask_screenshots(s: &str) -> String {
    let mut out = String::new();
    let delim = |c: char| c.is_whitespace() || c == '"' || c == '\'';
    for part in s.split_inclusive(delim) {
        let lower = part.to_ascii_lowercase();
        if let (Some(word), Some(end)) = (lower.find("screenshot"), lower.rfind(".png")) {
            if word < end {
                out.push_str("<screenshot>");
                out.push_str(&part[end + 4..]);
                continue;
            }
        }
        out.push_str(part);
    }
    out
}

fn leaves(v: &Value, emit: &mut impl FnMut(&str)) {
    match v {
        Value::String(s) => emit(s),
        Value::Array(items) => {
            for item in items {
                leaves(item, emit);
            }
        }
        Value::Object(map) => {
            for (k, item) in map {
                if k == "screenshot_path" {
                    continue;
                }
                match item {
                    Value::String(s) => {
                        let clean = if k == "summary" {
                            mask_screenshots(s)
                        } else {
                            s.clone()
                        };
                        if clean.chars().count() < MIN_LINE_CHARS {
                            emit(&format!("{k}: {clean}"));
                        } else {
                            emit(&clean);
                        }
                    }
                    Value::Number(_) | Value::Bool(_) => emit(&format!("{k}: {item}")),
                    _ => leaves(item, emit),
                }
            }
        }
        _ => {}
    }
}

fn tool_text(content: &Value, emit: &mut impl FnMut(&str)) {
    if let Some(parts) = content.as_array() {
        for part in parts {
            if let Some(s) = part["text"].as_str() {
                emit(s);
            } else if let Some(url) = part["image_url"]["url"]
                .as_str()
                .or_else(|| part["image_url"].as_str())
                .filter(|s| !s.is_empty())
            {
                emit(&format!(
                    "image_url:{:.24}",
                    format!("{:x}", Sha256::digest(url.as_bytes()))
                ));
            }
        }
        return;
    }
    let Some(mut s) = content.as_str() else {
        return;
    };
    if s.starts_with("<untrusted_tool_result source=\"") {
        if let Some((_, body)) = s.split_once("\n\n") {
            s = body
                .strip_suffix("\n</untrusted_tool_result>")
                .unwrap_or(body);
        }
    }
    if s.starts_with("<persisted-output>\n") {
        if let Some((header, rest)) = s.split_once("\nFull output saved to: ") {
            emit(header);
            s = rest.split_once('\n').map_or("", |(_, tail)| tail);
        }
    }
    s = s.trim_start();
    if s.starts_with('{') || s.starts_with('[') {
        let mut stream = serde_json::Deserializer::from_str(s).into_iter::<Value>();
        if let Some(Ok(v)) = stream.next() {
            if v["guardrail_refusal"] == true
                || (v["dedup"] == true && v["content_returned"] == false)
            {
                return;
            }
            leaves(&v, emit);
            s = &s[stream.byte_offset()..];
        }
    }
    if !s
        .trim_start()
        .to_ascii_lowercase()
        .starts_with("[amateras note: this result is byte-identical")
    {
        emit(s);
    }
}

#[derive(Default)]
pub struct TurnCompactionGuard {
    seen: HashSet<[u8; 8]>,
    order: VecDeque<[u8; 8]>,
    total: usize,
    novel: usize,
    pub strikes: usize,
    pub paused: bool,
}

impl TurnCompactionGuard {
    pub fn observe_tool_rows(&mut self, rows: &[Value]) {
        for row in rows.iter().filter(|r| r["role"] == "tool") {
            let mut local = HashSet::new();
            tool_text(&row["content"], &mut |s| {
                for raw in s.lines() {
                    let line = raw.split_whitespace().collect::<Vec<_>>().join(" ");
                    let n = line.chars().count();
                    if n < MIN_LINE_CHARS {
                        continue;
                    }
                    let mut key = [0u8; 8];
                    key.copy_from_slice(&Sha256::digest(line.as_bytes())[..8]);
                    if !local.insert(key) {
                        continue;
                    }
                    self.total = self.total.saturating_add(n);
                    if self.seen.insert(key) {
                        self.novel = self.novel.saturating_add(n);
                        self.order.push_back(key);
                        if self.order.len() > MAX_FINGERPRINTS {
                            if let Some(old) = self.order.pop_front() {
                                self.seen.remove(&old);
                            }
                        }
                    }
                }
            });
        }
    }

    pub fn admits_skip(&self, agent: &Value, tokens: u64) -> bool {
        self.paused && request_fits_with_output_reserve(agent, &Value::from(tokens))
    }

    /// True once per turn, when the host should emit the automatic-summary pause warning.
    pub fn note_compaction(&mut self, elective: bool, committed: bool) -> bool {
        if !elective || !committed {
            return false;
        }
        let total = std::mem::take(&mut self.total);
        let novel = std::mem::take(&mut self.novel);
        if total < NOVEL_MIN_CHARS {
            return false;
        }
        self.strikes = if novel >= NOVEL_MIN_CHARS && novel.saturating_mul(20) >= total {
            0
        } else {
            self.strikes.saturating_add(1)
        };
        if !self.paused && self.strikes >= PAUSE_STRIKES {
            self.paused = true;
            return true;
        }
        false
    }
}

pub fn idle_reference_timestamp(messages: &[Value], turn: Option<usize>) -> Option<f64> {
    messages
        .iter()
        .take(turn.unwrap_or(messages.len()))
        .filter_map(|m| m["timestamp"].as_f64())
        .filter(|t| t.is_finite() && *t > 0.0)
        .reduce(f64::max)
}

#[derive(Clone, Copy, Debug)]
pub struct IdleAdmission {
    pub tokens: u64,
    pub floor_tokens: u64,
    pub last_compaction_tokens: u64,
}

#[derive(Default, Debug)]
pub struct Pressure {
    pub tokens: u64,
    pub threshold: u64,
    pub max_attempts: usize,
    pub enabled: bool,
    pub cooldown: bool,
    pub awaiting_usage: bool,
    pub defer_to_usage: bool,
    pub prepared_running: bool,
    pub review_first_request: bool,
    pub should_compress: bool,
}

pub fn idle_compaction_admission(
    p: &Pressure,
    gap: f64,
    after: f64,
    ratio: f64,
    last: u64,
) -> Option<IdleAdmission> {
    if !p.enabled
        || p.awaiting_usage
        || p.cooldown
        || !gap.is_finite()
        || !after.is_finite()
        || after <= 0.0
        || gap < after
        || !ratio.is_finite()
        || ratio < 0.0
    {
        return None;
    }
    let floor = (p.threshold as f64 * ratio) as u64;
    (p.tokens > floor.saturating_add(last)).then_some(IdleAdmission {
        tokens: p.tokens,
        floor_tokens: floor,
        last_compaction_tokens: last,
    })
}

#[derive(Default, Debug)]
pub struct CompactionOutcome {
    pub messages: Vec<Value>,
    pub active_system_prompt: Option<String>,
    pub conversation_history: Option<Vec<Value>>,
    pub current_turn_user_idx: usize,
    pub compressed: bool,
    pub blocked: bool,
}

#[derive(Default)]
pub struct PreflightGateVerdict {
    pub transcript: CompactionOutcome,
    pub api_call_count: usize,
    pub compression_attempts: usize,
    pub last_preflight_pressure: Option<u64>,
    pub provider_overflow_recovery_pending: bool,
    pub compression_timeout_exhausted: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Fallthrough,
    Continue,
    Timeout,
    Handoff,
    Deferred,
    OverflowExhausted,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Idle,
    TurnStart,
    PreApi,
    PostTool,
}
pub enum Pass {
    Committed(CompactionOutcome),
    Interrupted(Option<CompactionOutcome>),
    TransientBlock,
    TimedOut,
    Unchanged,
}

/// A committed transcript must include the reanchored user index, updated history
/// and any temporarily detached, undispatched steer rows.
use crate::agent::conversation_compression::CompressionProgress;
pub trait PreflightHost {
    fn compression_progress(&mut self, _status: CompressionProgress) {}
    fn idle_seconds(&self) -> Option<u64> {
        None
    }
    fn compress(
        &mut self,
        input: &CompactionOutcome,
        phase: Phase,
        tokens: u64,
        overflow: bool,
    ) -> Pass;
    fn grow_window(&mut self, _tokens: u64) -> bool {
        false
    }
    fn project(&mut self, _input: &CompactionOutcome, _tokens: u64) -> Option<CompactionOutcome> {
        None
    }
    fn refund_iteration(&mut self);
    fn reset_retries(&mut self);
    fn warn_paused(&mut self, _strikes: usize) {}
    fn reference_only(&self, _out: &CompactionOutcome) -> bool {
        false
    }
    fn persist_deferred(&mut self, out: &CompactionOutcome);
}

fn refund(host: &mut impl PreflightHost, v: &mut PreflightGateVerdict) {
    if v.api_call_count > 0 {
        v.api_call_count -= 1;
        host.refund_iteration();
    }
}

pub fn run_preflight_gate(
    host: &mut impl PreflightHost,
    agent: &Value,
    v: &mut PreflightGateVerdict,
    p: &Pressure,
    guard: &mut TurnCompactionGuard,
) -> Action {
    if p.tokens < p.threshold {
        v.provider_overflow_recovery_pending = false;
    }
    if let Some(prev) = v.last_preflight_pressure {
        if p.tokens >= p.threshold && u128::from(p.tokens) * 100 >= u128::from(prev) * 95 {
            v.transcript.blocked = true;
        }
    }
    run_preflight_compression(host, agent, v, p, guard)
}

pub fn run_preflight_compression(
    host: &mut impl PreflightHost,
    agent: &Value,
    v: &mut PreflightGateVerdict,
    p: &Pressure,
    guard: &mut TurnCompactionGuard,
) -> Action {
    let overflow = v.provider_overflow_recovery_pending;
    let fits = request_fits_with_output_reserve(agent, &Value::from(p.tokens));
    if overflow && p.cooldown {
        host.persist_deferred(&v.transcript);
        return Action::Deferred;
    }
    if p.enabled
        && v.transcript.messages.len() > 1
        && v.compression_attempts < p.max_attempts
        && !p.review_first_request
        && (overflow || (!v.transcript.blocked && !p.defer_to_usage))
        && !p.cooldown
        && p.should_compress
        && !p.prepared_running
    {
        if host.grow_window(p.tokens) {
            refund(host, v);
            return Action::Continue;
        }
        if !overflow {
            if guard.admits_skip(agent, p.tokens) {
                return Action::Fallthrough;
            }
            if let Some(out) = host.project(&v.transcript, p.tokens) {
                v.transcript = out;
                refund(host, v);
                return Action::Continue;
            }
        }
        host.compression_progress(CompressionProgress::PreApi { tokens: p.tokens });
        match host.compress(&v.transcript, Phase::PreApi, p.tokens, overflow) {
            Pass::Interrupted(out) => {
                if let Some(out) = out {
                    v.transcript = out;
                }
                v.last_preflight_pressure = None;
                refund(host, v);
                return Action::Continue;
            }
            Pass::TimedOut if overflow || !fits => {
                v.compression_attempts += 1;
                v.compression_timeout_exhausted = true;
                refund(host, v);
                return Action::Timeout;
            }
            Pass::TransientBlock | Pass::TimedOut => v.last_preflight_pressure = None,
            pass => {
                v.compression_attempts += 1;
                v.last_preflight_pressure = Some(p.tokens);
                if let Pass::Committed(mut out) = pass {
                    out.compressed = true;
                    v.transcript = out;
                    if guard.note_compaction(!overflow, true) {
                        host.warn_paused(guard.strikes);
                    }
                }
                host.reset_retries();
                refund(host, v);
                return if host.reference_only(&v.transcript) {
                    Action::Handoff
                } else {
                    Action::Continue
                };
            }
        }
    }
    if overflow && !fits {
        return Action::OverflowExhausted;
    }
    v.provider_overflow_recovery_pending = false;
    Action::Fallthrough
}

pub fn run_turn_start_compaction(
    host: &mut impl PreflightHost,
    out: &mut CompactionOutcome,
    p: &Pressure,
    idle: Option<IdleAdmission>,
) -> Action {
    if !p.enabled
        || p.cooldown
        || p.awaiting_usage
        || p.prepared_running
        || out.messages.len() < 2
        || out.blocked
    {
        return Action::Fallthrough;
    }
    let (phase, tokens) = match idle {
        Some(info) => (Phase::Idle, info.tokens),
        None if p.should_compress && !p.defer_to_usage && p.max_attempts > 0 => {
            (Phase::TurnStart, p.tokens)
        }
        _ => return Action::Fallthrough,
    };
    if phase == Phase::TurnStart {
        if let Some(projected) = host.project(out, tokens) {
            *out = projected;
            return Action::Continue;
        }
    }
    if phase == Phase::TurnStart {
        host.compression_progress(CompressionProgress::Preflight {
            tokens,
            threshold: p.threshold,
        });
    } else if let Some(seconds) = host.idle_seconds() {
        host.compression_progress(CompressionProgress::Idle { seconds, tokens });
    }
    match host.compress(out, phase, tokens, false) {
        Pass::Committed(mut next) => {
            next.compressed = true;
            *out = next;
            Action::Continue
        }
        Pass::Interrupted(next) => {
            if let Some(next) = next {
                *out = next;
            }
            Action::Continue
        }
        Pass::TimedOut => {
            out.blocked = true;
            Action::Timeout
        }
        Pass::TransientBlock | Pass::Unchanged => {
            out.blocked = true;
            Action::Fallthrough
        }
    }
}

pub fn compress_after_tool_results(
    host: &mut impl PreflightHost,
    agent: &Value,
    v: &mut PreflightGateVerdict,
    p: &Pressure,
    guard: &mut TurnCompactionGuard,
) -> Action {
    if !p.enabled
        || p.cooldown
        || p.awaiting_usage
        || p.prepared_running
        || !p.should_compress
        || v.compression_attempts >= p.max_attempts
        || guard.admits_skip(agent, p.tokens)
    {
        return Action::Fallthrough;
    }
    if let Some(projected) = host.project(&v.transcript, p.tokens) {
        v.transcript = projected;
        return Action::Fallthrough;
    }
    match host.compress(&v.transcript, Phase::PostTool, p.tokens, false) {
        Pass::Committed(mut out) => {
            out.compressed = true;
            v.transcript = out;
            v.compression_attempts += 1;
            if guard.note_compaction(true, true) {
                host.warn_paused(guard.strikes);
            }
            host.reset_retries();
            if host.reference_only(&v.transcript) {
                return Action::Handoff;
            }
        }
        Pass::Interrupted(next) => {
            if let Some(out) = next {
                v.transcript = out;
            }
            return Action::Continue;
        }
        Pass::TimedOut => {
            v.compression_attempts += 1;
            return Action::Timeout;
        }
        Pass::Unchanged => v.compression_attempts += 1,
        Pass::TransientBlock => {}
    }
    Action::Fallthrough
}

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    CompactionOutcome {
        messages,
        active_system_prompt,
        conversation_history,
        current_turn_user_idx,
        compressed => false,
        blocked => false,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    IdleAdmission {
        tokens,
        floor_tokens,
        last_compaction_tokens,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    pub struct PostToolCompressionVerdict {
        end_turn: bool,
        messages: Vec<std::collections::BTreeMap<String, serde_json::Value>>,
        active_system_prompt: serde_json::Value,
        conversation_history: serde_json::Value,
        compression_attempts: i64,
        final_response: serde_json::Value,
        turn_exit_reason: serde_json::Value,
        current_turn_user_idx: i64,
    }
}

crate::native::patterns::compiled!(PATH_TOKEN_SEPARATORS_PATTERN, r#"([\s\"']+)"#);

crate::native::patterns::compiled!(PNG_SUFFIX_PATTERN, r#"(?i)\.png"#);

crate::native::inputs::fields! {
    Msg {
        timestamp,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Part {
        image_url,
        type_field ["type"],
    }
    Row {
        api_content,
        content,
        role,
    }
}

pub const NOVEL_MIN_FRACTION: f64 = 0.05;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Value {
        content_returned,
        dedup,
        guardrail_refusal,
    }
}

crate::native::inputs::required! {
    Anchor {
        prompt_tokens,
    }
    Part {
        text,
    }
    Usage {
        prompt_tokens,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Img {
        url,
    }
}

crate::native::inputs::assign! {
    Kwargs {
        set_accept ["accept"],
        set_account_as_cold ["account_as_cold"],
        set_cold_cache ["cold_cache"],
        set_turn_start ["turn_start"],
    }
}

crate::native::inputs::checks! {
    Part {
        type_is_image_url ["type"] eq => "image_url",
    }
    Row {
        role_is_tool ["role"] eq => "tool",
    }
    Value {
        content_returned_is_false ["content_returned"] eq => false,
        dedup_is_true ["dedup"] eq => true,
        guardrail_refusal_is_true ["guardrail_refusal"] eq => true,
    }
}
