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
                && (fits || (pass.new_bytes as f64) < pass.old_bytes as f64 * 0.95)
            {
                return Restart;
            }
            return StripToolImages;
        }
        if self.reduced_context
            || pass.new_count < pass.old_count
            || pass.new_tokens < pass.old_tokens
        {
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
