//! Prepare at most one summary for a session. The worker sees owned snapshots
//! and cannot commit. The owner validates the exact prefix before adoption.
use super::{
    context_accounting::{current_image_token_cost, image_cost_context, UsageStore},
    conversation_compression_deadline::{
        current_fence, monotonic_seconds, CompressionClock, AUX_COMPRESSION_TIMEOUT_FLOOR_SECONDS,
    },
    conversation_compression_fence::CompressionCommitFence,
    row_kinds::truthy,
    session::rough_tokens,
};
use serde_json::{json, Value};
use std::{
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Condvar, Mutex,
    },
    thread::{self, JoinHandle},
    time::Duration,
};

pub const PREPARE_BAND_RATIO: f64 = 0.12;
pub const SAVED_SUMMARY_KEY: &str = "_prepared_compaction_summary";
const FAILED_PASS_BACKOFF_SECONDS: f64 = 60.;
const WAIT_POLL_SECONDS: f64 = 0.5;
const SUMMARY_CALL_STATE: &[&str] = &[
    "summary_model",
    "_last_aux_model_failure_error",
    "_last_aux_model_failure_model",
    "_last_aux_resolved_model",
];
const TELEMETRY: &[&str] = &[
    "aux_prompt_tokens",
    "aux_output_reservation",
    "aux_provider",
    "aux_model",
    "effective_aux_context",
    "fit_margin",
    "aux_call_duration_ms",
    "queue_wait_ms",
    "prompt_build_ms",
    "time_to_first_progress_ms",
    "summary_generation_ms",
    "summary_input_chars",
    "summary_input_sampled_chars",
    "summary_input_omitted_chars",
    "summary_input_record_count",
    "summary_input_sampled_record_count",
    "summary_input_elided_record_count",
    "fallback_used",
    "failure_class",
];

fn fields(source: &Value, names: &[&str]) -> Value {
    Value::Object(
        names
            .iter()
            .filter_map(|&k| source.get(k).map(|v| (k.to_owned(), v.clone())))
            .collect(),
    )
}

// The persisted v1 identity uses BLAKE2b with an eight-byte digest. A
// truncated 64-byte digest would not interoperate with existing snapshots.
fn text_digest(bytes: &[u8]) -> String {
    const IV: [u64; 8] = [
        0x6a09e667f3bcc908,
        0xbb67ae8584caa73b,
        0x3c6ef372fe94f82b,
        0xa54ff53a5f1d36f1,
        0x510e527fade682d1,
        0x9b05688c2b3e6c1f,
        0x1f83d9abfb41bd6b,
        0x5be0cd19137e2179,
    ];
    const ORDER: [[usize; 16]; 10] = [
        [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15],
        [14, 10, 4, 8, 9, 15, 13, 6, 1, 12, 0, 2, 11, 7, 5, 3],
        [11, 8, 12, 0, 5, 2, 15, 13, 10, 14, 3, 6, 7, 1, 9, 4],
        [7, 9, 3, 1, 13, 12, 11, 14, 2, 6, 5, 10, 4, 0, 15, 8],
        [9, 0, 5, 7, 2, 4, 10, 15, 14, 1, 11, 12, 6, 8, 3, 13],
        [2, 12, 6, 10, 0, 11, 8, 3, 4, 13, 7, 5, 15, 14, 1, 9],
        [12, 5, 1, 15, 14, 13, 4, 10, 0, 7, 6, 3, 9, 2, 8, 11],
        [13, 11, 7, 14, 12, 1, 3, 9, 5, 0, 15, 4, 8, 6, 2, 10],
        [6, 15, 14, 9, 11, 3, 0, 8, 12, 2, 13, 7, 1, 4, 10, 5],
        [10, 2, 8, 4, 7, 6, 1, 5, 15, 11, 9, 14, 3, 12, 13, 0],
    ];
    fn mix(v: &mut [u64; 16], a: usize, b: usize, c: usize, d: usize, x: u64, y: u64) {
        v[a] = v[a].wrapping_add(v[b]).wrapping_add(x);
        v[d] = (v[d] ^ v[a]).rotate_right(32);
        v[c] = v[c].wrapping_add(v[d]);
        v[b] = (v[b] ^ v[c]).rotate_right(24);
        v[a] = v[a].wrapping_add(v[b]).wrapping_add(y);
        v[d] = (v[d] ^ v[a]).rotate_right(16);
        v[c] = v[c].wrapping_add(v[d]);
        v[b] = (v[b] ^ v[c]).rotate_right(63);
    }
    let mut hash = IV;
    hash[0] ^= 0x01010008;
    let mut offset = 0;
    loop {
        let mut block = [0u8; 128];
        let n = (bytes.len() - offset).min(128);
        block[..n].copy_from_slice(&bytes[offset..offset + n]);
        offset += n;
        let mut words = [0u64; 16];
        for (word, chunk) in words.iter_mut().zip(block.chunks_exact(8)) {
            *word = u64::from_le_bytes(chunk.try_into().unwrap());
        }
        let mut v = [0u64; 16];
        v[..8].copy_from_slice(&hash);
        v[8..].copy_from_slice(&IV);
        v[12] ^= offset as u64;
        if offset == bytes.len() {
            v[14] = !v[14];
        }
        for r in 0..12 {
            let order = &ORDER[r % 10];
            for i in 0..4 {
                mix(
                    &mut v,
                    i,
                    i + 4,
                    i + 8,
                    i + 12,
                    words[order[2 * i]],
                    words[order[2 * i + 1]],
                );
            }
            for i in 0..4 {
                mix(
                    &mut v,
                    i,
                    4 + (i + 1) % 4,
                    8 + (i + 2) % 4,
                    12 + (i + 3) % 4,
                    words[order[8 + 2 * i]],
                    words[order[9 + 2 * i]],
                );
            }
        }
        for i in 0..8 {
            hash[i] ^= v[i] ^ v[i + 8];
        }
        if offset == bytes.len() {
            break;
        }
    }
    format!("{:016x}", hash[0].swap_bytes())
}

fn text(row: &Value) -> String {
    fn part(p: &Value) -> &str {
        if let Some(s) = p.as_str() {
            return s;
        }
        let typ = p["type"].as_str().unwrap_or("").trim().to_ascii_lowercase();
        if matches!(
            typ.as_str(),
            "image" | "input_image" | "image_url" | "audio" | "input_audio"
        ) {
            return "";
        }
        [
            "text",
            "content",
            "input_text",
            "output_text",
            "summary_text",
        ]
        .iter()
        .find_map(|&k| p[k].as_str())
        .unwrap_or("")
    }
    let content = &row["content"];
    let mut visible = match content.as_array() {
        Some(parts) => parts
            .iter()
            .map(part)
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("\n"),
        None => part(content).to_owned(),
    };
    loop {
        let lower = visible.to_ascii_lowercase();
        let Some(open) = lower.find("<memory-context>") else {
            break;
        };
        let end = lower[open..]
            .find("</memory-context>")
            .map_or(open + "<memory-context>".len(), |n| {
                open + n + "</memory-context>".len()
            });
        visible.replace_range(open..end, "");
    }
    while let Some(pos) = visible.to_ascii_lowercase().find("</memory-context>") {
        visible.replace_range(pos..pos + "</memory-context>".len(), "");
    }
    loop {
        let lower = visible.to_ascii_lowercase();
        let Some(pos) = lower.find(
            "[system note: the following is recalled memory context, not new user input. treat as ",
        ) else {
            break;
        };
        let Some(end) = lower[pos..].find(".]") else {
            break;
        };
        let tail = visible[pos + end + 2..].trim_start().len();
        visible.replace_range(pos..visible.len() - tail, "");
    }
    visible.trim().to_owned()
}

pub type Identity = (String, Option<String>, String);

pub fn message_identity(row: &Value) -> Identity {
    if !row.is_object() {
        return ("?".into(), None, String::new());
    }
    let uid = row["message_uid"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let mut shape = row["role"].as_str().unwrap_or("").to_owned();
    if shape == "tool" {
        shape.push('\x1f');
        shape.push_str(row["tool_call_id"].as_str().unwrap_or(""));
        return (shape, uid, String::new());
    }
    for call in row["tool_calls"].as_array().into_iter().flatten() {
        shape.push('\x1f');
        shape.push_str(call["id"].as_str().unwrap_or(""));
        shape.push(':');
        shape.push_str(call["function"]["name"].as_str().unwrap_or(""));
    }
    (shape, uid, text_digest(text(row).as_bytes()))
}

pub fn prefix_identities(rows: &[Value], end: usize) -> Vec<Identity> {
    rows.iter().take(end).map(message_identity).collect()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Window {
    pub session_id: String,
    pub compress_start: usize,
    pub compress_end: usize,
    pub identities: Vec<Identity>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Miss(pub &'static str);

impl Window {
    pub fn matches(&self, rows: &[Value], session_id: &str, start: usize) -> Result<(), Miss> {
        if self.session_id != session_id {
            return Err(Miss("other_session"));
        }
        if self.compress_start != start {
            return Err(Miss("head_moved"));
        }
        if self.compress_end > rows.len() {
            return Err(Miss("transcript_shorter"));
        }
        if self.identities.len() != self.compress_end || start >= self.compress_end {
            return Err(Miss("shape_changed"));
        }
        for ((shape, uid, digest), row) in self.identities.iter().zip(rows) {
            let (now, current, fp) = message_identity(row);
            if *shape != now {
                return Err(Miss("shape_changed"));
            }
            if let (Some(a), Some(b)) = (uid, &current) {
                if a != b {
                    return Err(Miss("rewound"));
                }
            } else if *digest != fp {
                return Err(Miss("text_changed"));
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug)]
pub struct PreparedSummary {
    pub window: Window,
    pub summary: String,
    pub body: String,
    pub call_state: Value,
    pub telemetry: Value,
    pub waited: Option<f64>,
    pub restored: bool,
}

impl PreparedSummary {
    pub fn saved_row(&self) -> Value {
        json!({"version":1,"session_id":self.window.session_id,"compress_start":self.window.compress_start,
            "compress_end":self.window.compress_end,"identities":self.window.identities,
            "summary":self.summary,"body":self.body,"telemetry":fields(&self.telemetry,TELEMETRY)})
    }

    pub fn from_saved_row(row: &Value) -> Option<Self> {
        if row["version"] != 1 {
            return None;
        }
        let start = usize::try_from(row["compress_start"].as_u64()?).ok()?;
        let end = usize::try_from(row["compress_end"].as_u64()?).ok()?;
        let ids = row["identities"].as_array()?;
        if end <= start || ids.len() != end {
            return None;
        }
        let mut identities = Vec::with_capacity(end);
        for triple in ids {
            let [shape, uid, fp] = triple.as_array()?.as_slice() else {
                return None;
            };
            let uid = if uid.is_null() {
                None
            } else {
                Some(uid.as_str()?.to_owned()).filter(|v| !v.is_empty())
            };
            identities.push((shape.as_str()?.into(), uid, fp.as_str()?.into()));
        }
        Some(Self {
            window: Window {
                session_id: row["session_id"].as_str()?.into(),
                compress_start: start,
                compress_end: end,
                identities,
            },
            summary: row["summary"].as_str().filter(|s| !s.is_empty())?.into(),
            body: row["body"].as_str()?.into(),
            call_state: json!({}),
            telemetry: fields(&row["telemetry"], TELEMETRY),
            waited: None,
            restored: true,
        })
    }
}

pub struct PendingPass {
    pub window: Window,
    clock: CompressionClock,
    cancel: Mutex<Option<&'static str>>,
    observer: Mutex<Option<Arc<CompressionCommitFence>>>,
}
impl PendingPass {
    fn cancel(&self, code: &'static str) {
        self.cancel.lock().unwrap().get_or_insert(code);
    }
    pub fn cancel_reason(&self) -> Option<&'static str> {
        *self.cancel.lock().unwrap()
    }
    pub fn touch(&self) {
        if let Some(fence) = self.observer.lock().unwrap().clone() {
            fence.touch_progress();
        }
    }
    pub fn read(&self, seconds: f64) -> bool {
        self.observer
            .lock()
            .unwrap()
            .clone()
            .is_some_and(|fence| fence.extend_deadline(seconds))
    }
}

#[derive(Default)]
struct State {
    entry: Option<PreparedSummary>,
    pending: Option<Arc<PendingPass>>,
    taken: Option<Arc<PreparedSummary>>,
    boundaries: usize,
    retry_after: f64,
    needs_provider_context: bool,
    restored_for: Option<String>,
    unchecked: bool,
    spliced_attempt_id: Option<String>,
}

impl State {
    fn owns(&self, pending: &Arc<PendingPass>) -> bool {
        self.pending
            .as_ref()
            .is_some_and(|p| Arc::ptr_eq(p, pending))
    }
    fn discard(&mut self, code: &'static str) {
        self.taken = None;
        self.boundaries = self.boundaries.wrapping_add(1);
        self.entry = None;
        if let Some(pending) = self.pending.take() {
            pending.cancel(code);
        }
    }
}

#[derive(Default)]
pub struct PreparedCompaction {
    state: Mutex<State>,
    wake: Condvar,
}

#[derive(Clone, Default)]
pub struct SummaryOutput {
    pub summary: String,
    pub body: String,
    pub call_state: Value,
    pub telemetry: Value,
}

/// Immutable plan from the same cut planner and handoff scan as inline
/// compaction. Turns are copied before a caller hands them to the worker.
pub struct Plan {
    pub working: Vec<Value>,
    pub start: usize,
    pub end: usize,
    pub tail_start: usize,
    pub turns: Vec<Value>,
    pub focus: Option<String>,
}

pub struct PrepareOptions<'a> {
    pub agent: &'a Value,
    pub session_id: &'a str,
    pub origin: &'a str,
    pub native_compaction: bool,
    pub oneshot: bool,
}

impl PrepareOptions<'_> {
    fn blocked(&self, state: &State) -> bool {
        let agent = self.agent;
        let c = &agent["context_compressor"];
        if !truthy(&agent["compression_enabled"])
            || truthy(&agent["_persist_disabled"])
            || agent["api_mode"] == "codex_app_server"
            || self.native_compaction
            || state.needs_provider_context
            || self.session_id.is_empty()
        {
            return true;
        }
        if self.origin == "turn-end"
            && (self.oneshot
                || matches!(agent["platform"].as_str(), Some("cron" | "subagent"))
                || agent["_delegate_depth"].as_u64().unwrap_or(0) > 0)
        {
            return true;
        }
        if truthy(&c["awaiting_real_usage_after_compression"])
            || c["_fallback_compression_streak"].as_u64().unwrap_or(0) >= 2
            || truthy(&c["_refill_watch"]["tripped"])
        {
            return true;
        }
        let tokens = c["last_prompt_tokens"].as_u64().unwrap_or(0);
        let threshold = c["threshold_tokens"].as_u64().unwrap_or(0);
        let floor = (threshold as f64 * (1. - PREPARE_BAND_RATIO)) as u64;
        let now = monotonic_seconds();
        tokens == 0
            || threshold == 0
            || (tokens < floor) != (self.origin == "post-tool")
            || now < c["_summary_failure_cooldown_until"].as_f64().unwrap_or(0.)
            || now < state.retry_after
    }
}

struct Slot;
static ACTIVE: AtomicUsize = AtomicUsize::new(0);
impl Slot {
    fn acquire() -> Option<Self> {
        let mut n = ACTIVE.load(Ordering::Acquire);
        while n < 2 {
            match ACTIVE.compare_exchange_weak(n, n + 1, Ordering::AcqRel, Ordering::Acquire) {
                Ok(_) => return Some(Self),
                Err(observed) => n = observed,
            }
        }
        None
    }
}
impl Drop for Slot {
    fn drop(&mut self) {
        ACTIVE.fetch_sub(1, Ordering::AcqRel);
    }
}

pub fn forget_saved(store: &dyn UsageStore, session: &str) -> Result<(), String> {
    if session.is_empty() {
        return Ok(());
    }
    let mut patch = json!({});
    patch[SAVED_SUMMARY_KEY] = Value::Null;
    store.patch_model_config(session, patch)
}

impl PreparedCompaction {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn discard(&self, code: &'static str) {
        self.state.lock().unwrap().discard(code);
        self.wake.notify_all();
    }

    pub fn save(&self, store: &dyn UsageStore, session: &str) -> Result<(), String> {
        let row = {
            let mut state = self.state.lock().unwrap();
            let row = state
                .entry
                .as_ref()
                .filter(|e| e.window.session_id == session)
                .map(PreparedSummary::saved_row);
            state.discard("chat_closed");
            row
        };
        self.wake.notify_all();
        if let Some(row) = row {
            let mut patch = json!({});
            patch[SAVED_SUMMARY_KEY] = row;
            store.patch_model_config(session, patch)?;
            self.state.lock().unwrap().restored_for = None;
        }
        Ok(())
    }

    pub fn forget(&self, store: &dyn UsageStore, session: &str) -> Result<(), String> {
        self.discard("user_reset");
        self.state.lock().unwrap().restored_for = Some(session.to_owned());
        forget_saved(store, session)
    }

    pub fn restore(&self, store: &dyn UsageStore, session: &str) -> Result<bool, String> {
        if session.is_empty() {
            return Ok(false);
        }
        let epoch = {
            let mut state = self.state.lock().unwrap();
            if state.restored_for.as_deref() == Some(session) {
                return Ok(false);
            }
            state.restored_for = Some(session.to_owned());
            state.boundaries
        };
        let row = store.get_model_config_value(session, SAVED_SUMMARY_KEY)?;
        if row.is_null() {
            return Ok(false);
        }
        forget_saved(store, session)?;
        let Some(entry) = PreparedSummary::from_saved_row(&row) else {
            return Ok(false);
        };
        if entry.window.session_id != session {
            return Ok(false);
        }
        let mut state = self.state.lock().unwrap();
        if state.boundaries != epoch
            || state.restored_for.as_deref() != Some(session)
            || state.pending.is_some()
            || state.entry.is_some()
        {
            return Ok(false);
        }
        state.entry = Some(entry);
        state.unchecked = true;
        Ok(true)
    }

    pub fn revalidate(&self) {
        self.state.lock().unwrap().unchecked = true;
    }
    pub fn stop_for_provider_context(&self) {
        self.state.lock().unwrap().needs_provider_context = true;
    }

    pub fn has_running_pass(&self) -> bool {
        let state = self.state.lock().unwrap();
        !state.needs_provider_context
            && state.entry.is_none()
            && state
                .pending
                .as_ref()
                .is_some_and(|p| p.cancel_reason().is_none())
    }

    pub fn matching_running_pass(
        &self,
        rows: &[Value],
        session: &str,
        start: usize,
    ) -> Option<Arc<PendingPass>> {
        let pending = {
            let state = self.state.lock().unwrap();
            if state.needs_provider_context || state.entry.is_some() || session.is_empty() {
                return None;
            }
            state.pending.clone()?
        };
        pending.window.matches(rows, session, start).ok()?;
        self.is_pass_running(&pending).then_some(pending)
    }

    pub fn is_pass_running(&self, pending: &Arc<PendingPass>) -> bool {
        self.state.lock().unwrap().owns(pending) && pending.cancel_reason().is_none()
    }

    pub fn spliced_attempt_id(&self) -> Option<String> {
        self.state.lock().unwrap().spliced_attempt_id.clone()
    }

    /// The caller supplies an isolated summary worker with its existing
    /// routing and cancellation policy. Failure returns a cooldown deadline.
    pub fn maybe_prepare(
        self: &Arc<Self>,
        options: PrepareOptions<'_>,
        store: Option<&dyn UsageStore>,
        plan: impl FnOnce() -> Option<Plan>,
        generate: impl FnOnce(Vec<Value>, Option<String>, &PendingPass) -> Result<SummaryOutput, f64>
            + Send
            + 'static,
    ) -> std::io::Result<Option<JoinHandle<()>>> {
        {
            let mut state = self.state.lock().unwrap();
            state.taken = None;
            if options.blocked(&state) {
                return Ok(None);
            }
        }
        if let Some(store) = store {
            let _ = self.restore(store, options.session_id);
        }
        let epoch = {
            let state = self.state.lock().unwrap();
            if !state.unchecked && (state.entry.is_some() || state.pending.is_some()) {
                return Ok(None);
            }
            state.boundaries
        };
        let Some(plan) = plan() else { return Ok(None) };
        let (token, slot) = {
            let mut state = self.state.lock().unwrap();
            if state.boundaries != epoch || options.blocked(&state) {
                return Ok(None);
            }
            if state.unchecked {
                state.unchecked = false;
                let window = state
                    .entry
                    .as_ref()
                    .map(|e| &e.window)
                    .or_else(|| state.pending.as_ref().map(|p| &p.window));
                if let Some(miss) = window.and_then(|w| {
                    w.matches(&plan.working, options.session_id, w.compress_start)
                        .err()
                }) {
                    state.discard(miss.0);
                    self.wake.notify_all();
                }
            }
            if state.pending.is_some()
                || state.entry.is_some()
                || plan.start >= plan.end
                || plan.end > plan.working.len()
                || plan.tail_start != plan.end
                || plan.turns.is_empty()
            {
                return Ok(None);
            }
            let Some(slot) = Slot::acquire() else {
                return Ok(None);
            };
            let token = Arc::new(PendingPass {
                window: Window {
                    session_id: options.session_id.to_owned(),
                    compress_start: plan.start,
                    compress_end: plan.end,
                    identities: prefix_identities(&plan.working, plan.end),
                },
                cancel: Mutex::new(None),
                observer: Mutex::new(None),
                clock: CompressionClock::new(Arc::new(monotonic_seconds)),
            });
            state.pending = Some(token.clone());
            (token, slot)
        };
        let owner = self.clone();
        let pending = token.clone();
        let price = current_image_token_cost();
        let handle = thread::Builder::new()
            .name("compaction-prepare".into())
            .spawn(move || {
                let _slot = slot;
                let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    image_cost_context(Some(price), || {
                        pending
                            .clock
                            .bind(|| generate(plan.turns, plan.focus, &pending))
                    })
                }))
                .unwrap_or(Err(0.));
                let mut state = owner.state.lock().unwrap();
                if state.owns(&pending) {
                    state.pending = None;
                    match outcome {
                        Ok(output)
                            if !output.summary.is_empty() && pending.cancel_reason().is_none() =>
                        {
                            state.entry = Some(PreparedSummary {
                                window: pending.window.clone(),
                                summary: output.summary,
                                body: output.body,
                                call_state: fields(&output.call_state, SUMMARY_CALL_STATE),
                                telemetry: fields(&output.telemetry, TELEMETRY),
                                restored: false,
                                waited: None,
                            });
                        }
                        failure => {
                            state.retry_after = (monotonic_seconds() + FAILED_PASS_BACKOFF_SECONDS)
                                .max(failure.err().unwrap_or(0.));
                        }
                    }
                }
                owner.wake.notify_all();
            });
        if handle.is_err() {
            let mut state = self.state.lock().unwrap();
            if state.owns(&token) {
                state.pending = None;
            }
            self.wake.notify_all();
        }
        handle.map(Some)
    }

    pub fn take(
        &self,
        rows: &[Value],
        session: &str,
        start: usize,
        eligible: bool,
    ) -> Option<Arc<PreparedSummary>> {
        self.take_with(
            rows,
            session,
            start,
            eligible,
            AUX_COMPRESSION_TIMEOUT_FLOOR_SECONDS,
            || false,
            |messages| rough_tokens(messages, current_image_token_cost()),
        )
        .ok()
    }

    #[allow(clippy::too_many_arguments)]
    pub fn take_with(
        &self,
        rows: &[Value],
        session: &str,
        start: usize,
        eligible: bool,
        timeout: f64,
        cancelled: impl Fn() -> bool,
        estimate: impl Fn(&[Value]) -> usize,
    ) -> Result<Arc<PreparedSummary>, Miss> {
        let (entry, pending, epoch) = {
            let mut state = self.state.lock().unwrap();
            state.taken = None;
            if !eligible || state.needs_provider_context {
                let code = if state.needs_provider_context {
                    "provider_context"
                } else {
                    "fresh_required"
                };
                state.discard(code);
                self.wake.notify_all();
                return Err(Miss(code));
            }
            (state.entry.take(), state.pending.clone(), state.boundaries)
        };
        let entry = if let Some(entry) = entry {
            entry
        } else if let Some(pending) = pending {
            if let Err(miss) = pending.window.matches(rows, session, start) {
                let mut state = self.state.lock().unwrap();
                if state.owns(&pending) {
                    state.discard("superseded");
                }
                self.wake.notify_all();
                return Err(miss);
            }
            let started = monotonic_seconds();
            let fallback = started + timeout.max(0.);
            let fence = current_fence();
            *pending.observer.lock().unwrap() = fence.clone();
            let result = pending.clock.share_with_waiter(|| loop {
                let deadline = fence
                    .as_ref()
                    .and_then(|f| f.deadline_monotonic())
                    .unwrap_or(fallback);
                let delay = deadline - monotonic_seconds();
                let stop = cancelled() || fence.as_ref().is_some_and(|f| f.is_cancelled());
                let mut state = self.state.lock().unwrap();
                if epoch != state.boundaries || pending.cancel_reason().is_some() {
                    return Err(Miss("discarded_while_waiting"));
                }
                if !state.owns(&pending) {
                    if state
                        .entry
                        .as_ref()
                        .is_some_and(|e| e.window == pending.window)
                    {
                        return Ok(state.entry.take().unwrap());
                    }
                    return Err(Miss("pass_failed_while_waiting"));
                }
                if stop || delay <= 0. || !delay.is_finite() {
                    let reason = if stop {
                        "host_cancelled"
                    } else {
                        "wait_timeout"
                    };
                    pending.cancel(reason);
                    state.pending = None;
                    self.wake.notify_all();
                    return Err(Miss(reason));
                }
                drop(
                    self.wake
                        .wait_timeout(state, Duration::from_secs_f64(delay.min(WAIT_POLL_SECONDS)))
                        .unwrap(),
                );
            });
            *pending.observer.lock().unwrap() = None;
            let mut entry = result?;
            entry.waited = Some(monotonic_seconds() - started);
            entry
        } else {
            return Err(Miss("none"));
        };
        entry.window.matches(rows, session, start)?;
        let summary = json!({"role":"user","content":entry.summary});
        if estimate(&[summary]) >= estimate(&rows[start..entry.window.compress_end]) {
            return Err(Miss("would_grow"));
        }
        let mut state = self.state.lock().unwrap();
        if state.boundaries != epoch {
            return Err(Miss("discarded_while_waiting"));
        }
        let taken = Arc::new(entry);
        state.taken = Some(taken.clone());
        Ok(taken)
    }

    pub fn adopt(
        &self,
        prepared: &Arc<PreparedSummary>,
        compressor: &mut Value,
        record_summary_success: impl FnOnce(&str),
    ) -> bool {
        if !compressor.is_object() {
            return false;
        }
        {
            let mut state = self.state.lock().unwrap();
            if !state
                .taken
                .as_ref()
                .is_some_and(|entry| Arc::ptr_eq(entry, prepared))
            {
                return false;
            }
            state.taken = None;
            state.spliced_attempt_id = compressor["_active_compression_telemetry"]["attempt_id"]
                .as_str()
                .map(str::to_owned);
        }
        record_summary_success(&prepared.body);
        if !prepared.restored {
            if let Some(fields) = prepared.call_state.as_object() {
                for (key, value) in fields {
                    compressor[key.as_str()] = value.clone();
                }
            }
        }
        if let Some(telemetry) = compressor["_active_compression_telemetry"].as_object_mut() {
            for key in TELEMETRY {
                if let Some(value) = prepared.telemetry.get(*key).filter(|v| !v.is_null()) {
                    telemetry.insert((*key).to_owned(), value.clone());
                }
            }
            telemetry.insert("prepared_summary".into(), Value::Bool(true));
        }
        true
    }
}

pub fn hand_over(source: &mut Arc<PreparedCompaction>, target: &mut Arc<PreparedCompaction>) {
    *target = std::mem::take(source);
}

#[derive(Default)]
pub struct DeferredGuard {
    reserve: Option<(Value, u64)>,
    deferred: Option<Arc<PendingPass>>,
}

const CAP_INPUTS: &[&str] = &[
    "api_mode",
    "provider",
    "base_url",
    "model",
    "max_tokens",
    "reasoning_config",
    "request_overrides",
];

impl DeferredGuard {
    pub fn note_output_reserve(&mut self, agent: &Value, reserve: u64) {
        self.reserve = Some((fields(agent, CAP_INPUTS), reserve));
    }

    pub fn next_output_reserve(&self, agent: &Value) -> Option<u64> {
        let (noted, amount) = self.reserve.as_ref()?;
        (agent["_ephemeral_max_output_tokens"].is_null() && *noted == fields(agent, CAP_INPUTS))
            .then_some(*amount)
    }

    pub fn has_deferred_prepared_guard(&mut self, session: &str) -> bool {
        if self
            .deferred
            .as_ref()
            .is_some_and(|p| p.window.session_id == session)
        {
            return true;
        }
        self.deferred = None;
        false
    }

    pub fn is_deferred_prepared_active(
        &mut self,
        state: &PreparedCompaction,
        session: &str,
    ) -> bool {
        if self.has_deferred_prepared_guard(session)
            && self
                .deferred
                .as_ref()
                .is_some_and(|p| state.is_pass_running(p))
        {
            return true;
        }
        self.deferred = None;
        false
    }

    #[allow(clippy::too_many_arguments)]
    pub fn defer_for_running_prepared(
        &mut self,
        state: &PreparedCompaction,
        agent: &Value,
        plan: &Plan,
        request_tokens: u64,
        provider_overflow: bool,
        start_after_jump: Option<&mut dyn FnMut() -> bool>,
        cache_warm: bool,
        user_leading_cut: impl FnOnce(usize) -> usize,
    ) -> bool {
        if provider_overflow {
            return false;
        }
        let Some(total) = self
            .next_output_reserve(agent)
            .and_then(|reserve| request_tokens.checked_add(reserve))
        else {
            return false;
        };
        let c = &agent["context_compressor"];
        let session = c["_session_id"]
            .as_str()
            .filter(|sid| !sid.is_empty())
            .or_else(|| agent["session_id"].as_str())
            .unwrap_or("");
        if session.is_empty()
            || !c["context_length"]
                .as_u64()
                .is_some_and(|limit| limit > 0 && total <= limit)
        {
            return false;
        }
        if let Some(start) = start_after_jump {
            if !allow_tool_jump(agent, request_tokens, cache_warm) || !start() {
                return false;
            }
        }
        let Some(pending) = state.matching_running_pass(&plan.working, session, plan.start) else {
            return false;
        };
        if user_leading_cut(pending.window.compress_end) != pending.window.compress_end {
            return false;
        }
        self.deferred = Some(pending);
        true
    }
}

pub fn allow_tool_jump(agent: &Value, pressure: u64, cache_warm: bool) -> bool {
    let c = &agent["context_compressor"];
    let usage = &agent["_last_turn_usage"];
    if !cache_warm
        || truthy(&agent["compression_checkpoint_required"])
        || truthy(&agent["_interrupt_requested"])
        || truthy(&agent["_steer_undispatched_rows"])
        || pressure < c["threshold_tokens"].as_u64().unwrap_or(u64::MAX)
        || usage["prompt_tokens"] != c["last_prompt_tokens"]
    {
        return false;
    }
    let read = usage["cache_read_tokens"].as_u64().unwrap_or(0);
    read > 0
        && read <= c["last_prompt_tokens"].as_u64().unwrap_or(0)
        && u128::from(read) * 4 >= u128::from(pressure) * 3
}

crate::native::inputs::fields! {
    Msg {
        content,
        role || "",
        tool_call_id || "",
        tool_calls || [],
    }
    Usage {
        cache_read_tokens,
        prompt_tokens,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Row {
        version,
    }
}

crate::native::inputs::required! {
    Row {
        body,
        compress_end,
        compress_start,
        identities,
        session_id,
        summary,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Fn {
        name => "",
    }
    Tc {
        function || {},
        id => "",
    }
}
