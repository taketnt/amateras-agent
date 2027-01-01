//! Synchronous stream state machine. The host owns scheduling, delivery authorization and redaction.
use super::{
    stream_consumer_directives::{display_text, has_pending_media_directive},
    stream_consumer_fallback::{continuation_text, split_text_chunks, visible_prefix},
    stream_consumer_fences::ensure_closed_code_fences,
    stream_consumer_redact::{redact_settled, redact_to_fixpoint},
    stream_consumer_think::{filter, StreamThinkFilter},
    stream_consumer_transport::{Action, Delivery, Mode, StreamHost, Transport},
};
use std::collections::VecDeque;

pub struct StreamConsumerConfig {
    pub edit_interval: f64,
    pub buffer_threshold: usize,
    pub cursor: String,
    pub buffer_only: bool,
    pub mode: Mode,
    pub message_limit: usize,
    pub reply_cap: Option<usize>,
}
impl Default for StreamConsumerConfig {
    fn default() -> Self {
        Self {
            edit_interval: 0.8,
            buffer_threshold: 24,
            cursor: " ▉".into(),
            buffer_only: false,
            mode: Mode::Edit,
            message_limit: 4096,
            reply_cap: None,
        }
    }
}
const SILENT: [&str; 4] = ["[SILENT]", "SILENT", "NO_REPLY", "NO REPLY"];
fn strip_silence(input: &str) -> &str {
    let text = input.trim_end();
    let line = text.rsplit('\n').next().unwrap_or("").trim();
    if SILENT.iter().any(|s| line.eq_ignore_ascii_case(s)) {
        return text
            .rsplit_once('\n')
            .map_or("", |(head, _)| head.trim_end());
    }
    text
}
fn clean(text: &str, host: &impl StreamHost) -> String {
    let shown = display_text(text);
    let scrubbed = redact_to_fixpoint(strip_silence(&shown), &|v| host.redact(v));
    ensure_closed_code_fences(&scrubbed).trim().to_owned()
}
struct Pending {
    target: String,
    queue: VecDeque<(Action, String)>,
    final_turn: bool,
    fallback: bool,
    overflow: Option<VecDeque<(Action, String)>>,
}
pub struct GatewayStreamConsumer {
    cfg: StreamConsumerConfig,
    pub transport: Transport,
    thought: StreamThinkFilter,
    segment: String,
    // Byte offsets in raw input and masked preview differ after replacement.
    consumed: usize,
    settled: String,
    ledger: String,
    progress: Vec<String>,
    dirty: usize,
    delivered: Vec<String>,
    final_payload: Option<String>,
    pending: Option<Pending>,
}
impl GatewayStreamConsumer {
    pub fn new(cfg: StreamConsumerConfig) -> Self {
        let mode = if cfg.buffer_only {
            Mode::Buffered
        } else {
            cfg.mode
        };
        let transport = Transport::new(mode, cfg.edit_interval, cfg.reply_cap);
        Self {
            cfg,
            transport,
            thought: StreamThinkFilter::default(),
            segment: String::new(),
            consumed: 0,
            settled: String::new(),
            ledger: String::new(),
            progress: vec![],
            dirty: 0,
            delivered: vec![],
            final_payload: None,
            pending: None,
        }
    }
    pub fn accepts_tool_progress(&self) -> bool {
        self.transport.mode == Mode::Native
    }
    pub fn on_tool_progress(&mut self, line: &str) {
        if self.accepts_tool_progress() && !line.is_empty() {
            self.progress.push(filter(line));
        }
    }
    pub fn on_delta(&mut self, text: &str) -> bool {
        if self.pending.is_some() || self.transport.declined || self.final_payload.is_some() {
            return false;
        }
        let visible = self.thought.push(text);
        if !visible.is_empty() {
            self.dirty = self.dirty.saturating_add(visible.chars().count());
            self.progress.clear();
            self.segment.push_str(&visible);
            self.ledger.push_str(&visible);
        }
        true
    }
    pub fn delivered_final_matches(&self, text: &str, host: &impl StreamHost) -> Option<bool> {
        let target = clean(&filter(text), host);
        if target.is_empty() {
            return None;
        }
        if self.delivered.contains(&target) || self.final_payload.as_ref() == Some(&target) {
            return Some(true);
        }
        if self.transport.uncertain {
            return None;
        }
        Some(false)
    }
    pub fn final_response_sent(&self) -> bool {
        self.final_payload.is_some()
    }
    pub fn has_durably_delivered_text(&self, text: &str, host: &impl StreamHost) -> bool {
        let target = clean(&filter(text), host);
        !target.is_empty() && self.delivered.contains(&target)
    }
    pub fn flush(&mut self, host: &mut impl StreamHost, now: f64, force: bool) -> Delivery {
        if self.pending.is_some() {
            return self.resume(host, now);
        }
        if self.transport.declined {
            return Delivery::Declined;
        }
        if self.transport.uncertain {
            return Delivery::Uncertain;
        }
        if self.transport.mode == Mode::Buffered || self.final_payload.is_some() {
            return Delivery::Buffered;
        }
        if !force && self.dirty < self.cfg.buffer_threshold && now < self.transport.next_at {
            return Delivery::Buffered;
        }
        let mut candidate = self.settled.clone();
        candidate.push_str(&self.segment[self.consumed..]);
        let (mut safe, n) = redact_settled(&candidate, &self.settled, false, &|s| host.redact(s));
        // The unsettled suffix is never rewritten. Keep the raw segment
        // for final reconciliation, including context-sensitive masks.
        self.consumed = self.segment.len() - (safe.len() - n);
        safe.truncate(n);
        self.settled = safe;
        let safe = self.settled.as_str();
        if has_pending_media_directive(&self.segment) || has_pending_media_directive(safe) {
            return Delivery::Buffered;
        }
        let last = safe
            .trim_end()
            .rsplit('\n')
            .next()
            .unwrap_or("")
            .trim()
            .to_ascii_uppercase();
        if !last.is_empty() && SILENT.iter().any(|m| m.starts_with(&last)) {
            return Delivery::Buffered;
        }
        let mut shown = clean(safe, host);
        if !self.progress.is_empty() {
            let progress = clean(&self.progress.join("\n"), host);
            if !progress.is_empty() {
                if !shown.is_empty() {
                    shown.push_str("\n\n---\n");
                }
                shown.push_str(&progress);
            }
        }
        if shown.is_empty() || (self.transport.message_id.is_none() && shown.chars().count() < 4) {
            return Delivery::Buffered;
        }
        let action = match self.transport.mode {
            Mode::Native => Action::Native,
            Mode::Draft => Action::Draft,
            Mode::Edit if self.transport.message_id.is_some() => Action::Edit,
            Mode::Edit => Action::Send,
            Mode::Buffered => return Delivery::Buffered,
        };
        if action != Action::Native {
            shown.push_str(&self.cfg.cursor);
        }
        if shown == self.transport.preview
            || host.measure(&shown) > self.cfg.message_limit
            || self.transport.ceiling.exceeds(
                host.message_count(&shown),
                self.transport.message_id.is_some(),
            )
        {
            return Delivery::Buffered;
        }
        let status = self.transport.transmit(host, action, &shown, false, now);
        if status == Delivery::Sent {
            self.dirty = 0;
        }
        if status == Delivery::Failed {
            self.transport.mode = Mode::Buffered;
        }
        status
    }
    fn chunks(&self, host: &impl StreamHost, text: &str) -> Vec<String> {
        split_text_chunks(text, self.cfg.message_limit, &|s| host.measure(s))
    }
    fn queue(&mut self, host: &impl StreamHost, target: String, final_turn: bool) {
        let editing = self.transport.message_id.is_some() && self.transport.mode == Mode::Edit;
        let confirmed = self
            .transport
            .partial
            .then(|| visible_prefix(&self.transport.preview, &self.cfg.cursor));
        let payload = confirmed
            .as_deref()
            .and_then(|p| target.strip_prefix(p))
            .unwrap_or(&target);
        if confirmed.is_some() {
            self.transport.continuation = payload.len() != target.len();
        }
        let chunks = self.chunks(host, payload);
        let need = self
            .transport
            .ceiling
            .need(&chunks, |s| host.message_count(s));
        let mut queue = VecDeque::new();
        if need > 0 && self.transport.ceiling.exceeds(need, editing) {
            queue.push_back((Action::File, payload.to_owned()));
        } else if confirmed.is_none()
            && self.transport.mode == Mode::Buffered
            && !self.transport.preview.is_empty()
        {
            let prefix = visible_prefix(&self.transport.preview, &self.cfg.cursor);
            let tail = continuation_text(&target, &prefix);
            self.transport.continuation = tail != target;
            for part in self.chunks(host, &tail) {
                queue.push_back((Action::Send, part));
            }
        } else {
            for (i, part) in chunks.into_iter().enumerate() {
                let action = if i == 0 && self.transport.mode == Mode::Native {
                    Action::Native
                } else if i == 0 && editing {
                    Action::Edit
                } else {
                    Action::Send
                };
                queue.push_back((action, part));
            }
        }
        self.pending = Some(Pending {
            target,
            queue,
            final_turn,
            fallback: false,
            overflow: None,
        });
    }
    /// Resume only unsent frames. An uncertain operation is never automatically repeated.
    pub fn resume(&mut self, host: &mut impl StreamHost, now: f64) -> Delivery {
        let Some(mut work) = self.pending.take() else {
            return Delivery::Buffered;
        };
        let mut resumed_partial = false;
        while let Some((action, body)) = work.queue.front().cloned() {
            if action != Action::File && host.measure(&body) > self.cfg.message_limit {
                self.pending = Some(work);
                return Delivery::Failed;
            }
            let status = self.transport.transmit(host, action, &body, true, now);
            match status {
                Delivery::Sent => {
                    work.queue.pop_front();
                }
                Delivery::Failed if self.transport.partial => {
                    // This receipt belongs to the current frame, not the
                    // entire answer. Keep subsequent chunks in their order.
                    let tail = &body[self.transport.preview.len()..];
                    work.queue.pop_front();
                    if !tail.is_empty() {
                        work.queue.push_front((Action::Send, tail.to_owned()));
                    }
                    // A single frame may have opened multiple platform messages.
                    // Recheck the whole remainder against the turn's reply cap.
                    if !work.fallback
                        && self.transport.ceiling.cap.is_some()
                        && !work.queue.is_empty()
                    {
                        let need = work.queue.iter().fold(0usize, |n, (_, s)| {
                            n.saturating_add(host.message_count(s).max(1))
                        });
                        if self.transport.ceiling.exceeds(need, false) {
                            let file = work
                                .queue
                                .iter()
                                .map(|(_, s)| s.as_str())
                                .collect::<Vec<_>>()
                                .join("\n");
                            work.overflow = Some(std::mem::take(&mut work.queue));
                            work.queue.push_back((Action::File, file));
                        }
                    }
                    if !tail.is_empty() {
                        if resumed_partial {
                            self.pending = Some(work);
                            return Delivery::Buffered;
                        }
                        resumed_partial = true;
                    }
                }
                Delivery::Failed
                    if !work.fallback
                        && matches!(action, Action::File | Action::Edit | Action::Native) =>
                {
                    work.fallback = true;
                    if action == Action::File {
                        self.transport.ceiling.handoff_failed = true;
                        if let Some(queue) = work.overflow.take() {
                            work.queue = queue;
                            continue;
                        }
                    }
                    let prefix = visible_prefix(&self.transport.preview, &self.cfg.cursor);
                    let suffix = if action == Action::File && self.transport.continuation {
                        body
                    } else {
                        continuation_text(&work.target, &prefix)
                    };
                    self.transport.continuation = suffix != work.target;
                    work.queue = self
                        .chunks(host, &suffix)
                        .into_iter()
                        .map(|part| (Action::Send, part))
                        .collect();
                }
                other => {
                    self.pending = Some(work);
                    return other;
                }
            }
        }
        if !work.target.is_empty() {
            self.delivered.push(work.target.clone());
        }
        if work.final_turn {
            self.final_payload = Some(work.target);
        }
        self.segment.clear();
        self.consumed = 0;
        self.settled.clear();
        self.dirty = 0;
        self.progress.clear();
        self.transport.reset_segment();
        Delivery::Sent
    }
    pub fn on_segment_break(&mut self, host: &mut impl StreamHost, now: f64) -> Delivery {
        if self.transport.declined {
            return Delivery::Declined;
        }
        if self.transport.uncertain {
            return Delivery::Uncertain;
        }
        if self.pending.is_some() {
            return self.resume(host, now);
        }
        if has_pending_media_directive(&self.segment) {
            return Delivery::Buffered;
        }
        let shown = clean(&self.segment, host);
        if shown.is_empty() {
            self.progress.clear();
            return Delivery::Buffered;
        }
        self.queue(host, shown, false);
        self.resume(host, now)
    }
    pub fn close_for_approval_prompt(
        &mut self,
        host: &mut impl StreamHost,
        now: f64,
        reopen: bool,
    ) -> Delivery {
        let status = self.on_segment_break(host, now);
        if matches!(status, Delivery::Sent | Delivery::Buffered) && !reopen {
            self.transport.mode = Mode::Buffered;
        }
        status
    }
    pub fn on_commentary(&mut self, host: &mut impl StreamHost, text: &str, now: f64) -> Delivery {
        if self.pending.is_some() || !self.segment.is_empty() || self.thought.hidden() {
            return Delivery::Buffered;
        }
        let shown = clean(&filter(text), host);
        if shown.is_empty() {
            return Delivery::Buffered;
        }
        self.queue(host, shown, false);
        self.resume(host, now)
    }
    pub fn finish(
        &mut self,
        host: &mut impl StreamHost,
        final_text: Option<&str>,
        now: f64,
    ) -> Delivery {
        if self.transport.declined {
            return Delivery::Declined;
        }
        if self.transport.uncertain {
            return Delivery::Uncertain;
        }
        if self.pending.is_some() {
            let status = self.resume(host, now);
            if status != Delivery::Sent {
                return status;
            }
        }
        if self.final_payload.is_some() {
            return Delivery::Sent;
        }
        let tail = self.thought.flush();
        self.segment.push_str(&tail);
        self.ledger.push_str(&tail);
        let mut target = final_text
            .map(|v| clean(&filter(v), host))
            .unwrap_or_else(|| clean(&self.segment, host));
        if target.is_empty() {
            if self.transport.message_id.is_some() && self.transport.mode != Mode::Draft {
                let status = self
                    .transport
                    .transmit(host, Action::RemovePreview, "", true, now);
                if status != Delivery::Sent {
                    return status;
                }
            }
            return Delivery::Buffered;
        }
        if self.delivered.contains(&target) && self.transport.preview.is_empty() {
            self.final_payload = Some(target);
            return Delivery::Sent;
        }
        let full = target.clone();
        if !self.delivered.is_empty() && target == clean(&self.ledger, host) {
            target = clean(&self.segment, host);
        }
        if target.is_empty() {
            self.final_payload = Some(full);
            return Delivery::Sent;
        }
        self.queue(host, target, true);
        let status = self.resume(host, now);
        if status == Delivery::Sent {
            self.final_payload = Some(full);
        }
        status
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    pub struct Tick {
        got_done: bool => false,
        got_segment_break: bool => false,
        got_flush: bool => false,
        flush_event: serde_json::Value => null,
        got_reopen_seed: bool => false,
        approval_boundary: Option<Vec<serde_json::Value>> => null,
        commentary_text: Option<String> => null,
        update_visible: bool => false,
        draft_final_fresh_send: bool => false,
    }
}

crate::native::inputs::assign! {
    Meta {
        set_expect_edits ["expect_edits"] => true,
        set_notify ["notify"] => true,
        set_reply_to_message_id ["reply_to_message_id"],
    }
}
