//! Request sizing and recovery decisions. The host performs accepted compression or media changes.
use serde_json::Value;

fn bytes(messages: &[Value]) -> usize {
    serde_json::to_vec(messages).map_or(0, |b| b.len())
}
pub fn last_user_message_bytes(messages: &[Value]) -> usize {
    messages
        .iter()
        .rev()
        .find(|m| m["role"] == "user")
        .map_or(0, |m| bytes(std::slice::from_ref(m)))
}
pub fn effective_wire_messages<'a>(api: &'a [Value], history: &'a [Value]) -> &'a [Value] {
    if api.is_empty() {
        history
    } else {
        api
    }
}
pub fn user_turn_dominates_payload(messages: &[Value]) -> bool {
    let size = bytes(messages);
    size > 0 && last_user_message_bytes(messages).saturating_mul(2) >= size
}
pub fn clamp_output_cap(provider: u64, context: u64, request: u64) -> u64 {
    let local = context.saturating_sub(request);
    let available = if local > 0 {
        provider.min(local)
    } else {
        provider
    };
    available.saturating_sub(64).max(1)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum OverflowVerdict {
    Fallthrough,
    ShrinkImages {
        aggressive: bool,
    },
    Compress,
    StripToolImages,
    Restart,
    Retry,
    Deferred,
    Interrupted,
    Fail {
        reason: &'static str,
        compression_exhausted: bool,
    },
}

#[derive(Default)]
pub struct Recovery {
    pub compression_attempts: u32,
    pub max_attempts: u32,
    pub shrink_attempts: u32,
    pub context_length: u64,
    pub output_cap: Option<u64>,
    pub provider_overflow_pending: bool,
    pending: bool,
    user_dominates: bool,
    payload: bool,
    reduced_context: bool,
}

#[derive(Default)]
pub struct Evidence {
    pub declared_bytes: Option<usize>,
    pub shrinkable: bool,
    pub available_output: Option<u64>,
    pub output_cap_error: bool,
    pub provider_window: Option<u64>,
    pub estimated_input: u64,
    pub requested_output: u64,
    pub local_unexplained: bool,
}

#[derive(Default)]
pub struct Pass {
    pub interrupted: bool,
    pub locked: bool,
    pub transient: bool,
    pub summary_server_failure: bool,
    pub aborted: bool,
    pub timed_out: bool,
    pub old_bytes: usize,
    pub new_bytes: usize,
    pub old_count: usize,
    pub new_count: usize,
    pub old_tokens: u64,
    pub new_tokens: u64,
}

impl Pass {
    pub fn progress(&self) -> Option<super::conversation_compression::CompressionProgress> {
        use super::conversation_compression::CompressionProgress;
        if self.interrupted || self.locked || self.aborted || self.timed_out || self.transient {
            return None;
        }
        if self.new_count < self.old_count {
            return Some(CompressionProgress::Messages {
                before: self.old_count,
                after: self.new_count,
            });
        }
        (self.new_tokens > 0
            && u128::from(self.new_tokens) * 100 < u128::from(self.old_tokens) * 95)
            .then_some(CompressionProgress::Tokens {
                before: self.old_tokens,
                after: self.new_tokens,
            })
    }
}
impl Recovery {
    fn failure(&self, proved: bool) -> OverflowVerdict {
        let user = self.payload && self.user_dominates;
        OverflowVerdict::Fail {
            reason: if user {
                "payload_too_large"
            } else {
                "context_overflow"
            },
            compression_exhausted: proved && !user && self.output_cap.is_none(),
        }
    }

    pub fn recover_from_overflow(
        &mut self,
        reason: &str,
        wire: &[Value],
        e: &Evidence,
    ) -> OverflowVerdict {
        use OverflowVerdict::*;
        if self.pending {
            return Deferred;
        }
        self.payload = reason == "payload_too_large";
        self.output_cap = None;
        self.reduced_context = false;
        if self.payload {
            if e.shrinkable && self.shrink_attempts < 2 {
                self.shrink_attempts += 1;
                return ShrinkImages {
                    aggressive: self.shrink_attempts > 1,
                };
            }
            self.user_dominates = user_turn_dominates_payload(wire);
            if e.declared_bytes
                .is_some_and(|n| n > 0 && last_user_message_bytes(wire) >= n)
            {
                return Fail {
                    reason: "payload_too_large",
                    compression_exhausted: false,
                };
            }
        } else if reason == "context_overflow" || e.available_output.is_some() {
            if let Some(out) = e.available_output {
                self.output_cap = Some(clamp_output_cap(
                    out,
                    self.context_length,
                    e.estimated_input,
                ));
            } else if e.output_cap_error {
                return Fail {
                    reason: "format_error",
                    compression_exhausted: false,
                };
            } else {
                if let Some(new) = e
                    .provider_window
                    .filter(|n| *n > 0 && *n < self.context_length)
                {
                    self.context_length = new;
                    self.reduced_context = true;
                }
                if e.local_unexplained
                    && e.estimated_input
                        .saturating_add(e.requested_output)
                        .saturating_mul(2)
                        < self.context_length
                {
                    return self.failure(false);
                }
            }
        } else {
            return Fallthrough;
        }
        self.compression_attempts = self.compression_attempts.saturating_add(1);
        if self.compression_attempts > self.max_attempts {
            return self.failure(true);
        }
        self.pending = true;
        Compress
    }

    pub fn finish_compression(&mut self, pass: &Pass, declared: Option<usize>) -> OverflowVerdict {
        use OverflowVerdict::*;
        if !self.pending {
            return Fallthrough;
        }
        self.pending = false;
        if pass.interrupted {
            return Interrupted;
        }
        if pass.locked || pass.transient || pass.aborted && pass.summary_server_failure {
            self.compression_attempts = self.compression_attempts.saturating_sub(1);
            return Deferred;
        }
        if self.output_cap.is_some() {
            return Restart;
        }
        if pass.timed_out {
            return self.failure(false);
        }
        if self.payload {
            let fits =
                declared.is_some_and(|n| pass.new_bytes < n) && pass.new_bytes < pass.old_bytes;
            if pass.new_bytes > 0
                && (fits || (pass.new_bytes as u128) * 100 < (pass.old_bytes as u128) * 95)
            {
                return Restart;
            }
            return StripToolImages;
        }
        if self.reduced_context || pass.progress().is_some() {
            self.provider_overflow_pending = true;
            Restart
        } else {
            self.failure(!pass.aborted)
        }
    }
    pub fn finish_strip(&self, stripped: bool, aborted: bool) -> OverflowVerdict {
        if stripped {
            OverflowVerdict::Retry
        } else {
            self.failure(!aborted)
        }
    }
}

/// Size evidence contains no copies of the request, media or endpoint.
#[derive(Clone, Copy, Debug)]
pub(crate) struct PayloadLimit {
    pub limit: Option<usize>,
    pub user_too_large: bool,
    targets: [Option<usize>; 2],
}
impl PayloadLimit {
    pub fn from_request(request: &Value, message: &str) -> Option<Self> {
        use super::compaction::media::{
            compute_payload_image_target_bytes, parse_payload_limit_bytes,
        };
        let rows = request["messages"]
            .as_array()
            .filter(|rows| !rows.is_empty())?;
        let total = serde_json::to_vec(request).ok()?.len();
        let limit = parse_payload_limit_bytes(message);
        let user_too_large = limit.is_some_and(|n| last_user_message_bytes(rows) >= n);
        let targets = [false, true]
            .map(|aggressive| compute_payload_image_target_bytes(rows, total, message, aggressive));
        Some(Self {
            limit,
            user_too_large,
            targets,
        })
    }
    pub fn improved(self, before: &[Value], after: &[Value]) -> bool {
        let (old, new) = (bytes(before), bytes(after));
        new > 0
            && new < old
            && (self.limit.is_some_and(|limit| new < limit) || (new as f64) < (old as f64) * 0.95)
    }
}

/// The provider owns the image codec. Cache successful substitutions for
/// this turn only, without ever rewriting stored user or tool messages.
#[derive(Default)]
pub(crate) struct PayloadRecovery {
    images: super::compaction::media::ImageCache,
    attempts: usize,
}
impl PayloadRecovery {
    pub fn apply(&mut self, rows: &mut std::borrow::Cow<'_, [Value]>) {
        if self.images.has_cached_image_shrinks() {
            self.images
                .apply_cached_image_shrinks(&Default::default(), rows.to_mut());
        }
    }
    pub fn shrink(
        &mut self,
        agent: &crate::Agent,
        provider: &mut impl crate::Provider,
        e: PayloadLimit,
    ) -> bool {
        let Some(target) = e.targets.get(self.attempts).copied().flatten() else {
            return false;
        };
        self.attempts += 1;
        let mut rows = std::borrow::Cow::Borrowed(agent.history());
        self.apply(&mut rows);
        self.images.shrink_and_cache_image_parts(
            &Default::default(),
            rows.to_mut(),
            target,
            true,
            |src, limit| {
                if agent.interrupts.is_interrupt_requested() || !inline_image(src) {
                    return None;
                }
                provider
                    .shrink_inline_image(src, limit)
                    .filter(|url| inline_image(url))
            },
        )
    }
}
fn inline_image(url: &str) -> bool {
    url.split_once(',').is_some_and(|(prefix, data)| {
        matches!(
            prefix,
            "data:image/png;base64"
                | "data:image/jpeg;base64"
                | "data:image/webp;base64"
                | "data:image/gif;base64"
        ) && !data.is_empty()
            && data.is_ascii()
    })
}

crate::native::inputs::fields! {
    Msg {
        role,
    }
}

pub const UNEXPLAINED_REJECTION_FRACTION: f64 = 0.5;
pub const MAX_413_IMAGE_SHRINK_ATTEMPTS: usize = 2;

crate::native::inputs::assign! {
    Result {
        set_compression_exhausted ["compression_exhausted"] => true,
    }
}

crate::native::inputs::checks! {
    Msg {
        role_is_user ["role"] eq => "user",
    }
}
