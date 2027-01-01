//! Host-injected stream transport. The host performs authorization and records durable receipts.
use super::{
    stream_consumer_ceiling::StreamCeiling,
    stream_consumer_fallback::{
        fallback_flood_retry_delay, is_flood_error, send_failure_may_have_delivered,
    },
};
use serde_json::{json, Value};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Buffered,
    Edit,
    Draft,
    Native,
}
impl Mode {
    pub fn resolve(configured: &str, drafts: bool, native: bool) -> Self {
        match configured {
            "off" => Self::Buffered,
            _ if native => Self::Native,
            "draft" | "auto" if drafts => Self::Draft,
            _ => Self::Edit,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Send,
    Edit,
    Draft,
    Native,
    File,
    RemovePreview,
}
pub struct Frame<'a> {
    pub action: Action,
    pub content: &'a str,
    pub message_id: Option<&'a str>,
    pub finalize: bool,
    pub metadata: Value,
}
pub trait StreamHost {
    fn dispatch(&mut self, frame: Frame<'_>) -> Value;
    fn redact(&self, text: &str) -> String;
    fn measure(&self, text: &str) -> usize {
        text.chars().count()
    }
    fn message_count(&self, _text: &str) -> usize {
        1
    }
}
pub fn metadata_for_send(
    base: &Value,
    reply_to: Option<&str>,
    finalize: bool,
    expect_edits: bool,
) -> Value {
    let mut meta = if base.is_object() {
        base.clone()
    } else {
        json!({})
    };
    if let Some(id) = reply_to {
        meta["reply_to_message_id"] = json!(id);
    }
    if expect_edits {
        meta["expect_edits"] = json!(true);
    }
    if finalize {
        meta["notify"] = json!(true);
    }
    meta
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Delivery {
    Sent,
    Buffered,
    RetryAt(f64),
    Failed,
    Uncertain,
    Declined,
}
pub struct Transport {
    pub mode: Mode,
    pub message_id: Option<String>,
    pub preview: String,
    pub declined: bool,
    pub uncertain: bool,
    pub interval: f64,
    pub next_at: f64,
    pub ceiling: StreamCeiling,
    pub metadata: Value,
    pub reply_to: Option<String>,
    strikes: u8,
    pub(super) partial: bool,
    pub(super) continuation: bool,
}
impl Transport {
    pub fn new(mode: Mode, interval: f64, cap: Option<usize>) -> Self {
        let mut ceiling = StreamCeiling::default();
        ceiling.cap = cap;
        Self {
            mode,
            interval: interval.max(0.),
            ceiling,
            message_id: None,
            preview: String::new(),
            declined: false,
            uncertain: false,
            next_at: 0.,
            metadata: json!({}),
            reply_to: None,
            strikes: 0,
            partial: false,
            continuation: false,
        }
    }
    pub fn reset_segment(&mut self) {
        self.message_id = None;
        self.preview.clear();
        self.partial = false;
        self.continuation = false;
        self.strikes = 0;
        self.next_at = 0.;
    }
    pub fn transmit(
        &mut self,
        host: &mut impl StreamHost,
        action: Action,
        text: &str,
        finalize: bool,
        now: f64,
    ) -> Delivery {
        if self.declined {
            return Delivery::Declined;
        }
        if self.uncertain {
            return Delivery::Uncertain;
        }
        if now < self.next_at && self.strikes > 0 {
            return Delivery::RetryAt(self.next_at);
        }
        self.partial = false;
        let mut meta = metadata_for_send(
            &self.metadata,
            self.reply_to.as_deref(),
            finalize,
            !finalize,
        );
        if self.continuation {
            if let Some(m) = meta.as_object_mut() {
                m.remove("reply_to_message_id");
            }
        }
        let id = match action {
            Action::Edit | Action::Native | Action::RemovePreview => self.message_id.as_deref(),
            _ => None,
        };
        let result = host.dispatch(Frame {
            action,
            content: text,
            message_id: id,
            finalize,
            metadata: meta,
        });
        let raw = &result["raw_response"];
        if result["code"] == "egress_declined"
            || raw["code"] == "egress_declined"
            || result["declined"] == true
            || raw["declined"] == true
            || result["error_kind"] == "forbidden"
            || raw["egress_declined"] == true
            || result["error_code"] == "egress_declined"
        {
            self.declined = true;
            return Delivery::Declined;
        }
        if raw["delivery_uncertain"] == true
            || raw["ambiguous"] == true
            || (result["success"] != true && send_failure_may_have_delivered(&result))
        {
            self.ceiling.note_unknown();
            self.uncertain = true;
            return Delivery::Uncertain;
        }
        if raw["partial_overflow"] == true {
            if matches!(action, Action::Send | Action::Edit | Action::Native) {
                if let Some(prefix) = super::stream_consumer_fallback::confirmed_prefix(text, raw) {
                    self.ceiling.observe_delivered(&result);
                    self.preview = prefix.into();
                    self.message_id = [&raw["last_message_id"], &result["message_id"]]
                        .into_iter()
                        .find_map(|v| match v {
                            Value::String(s) if !s.trim().is_empty() && s != "__no_edit__" => {
                                Some(s.clone())
                            }
                            Value::Number(n) if n.as_u64() != Some(0) => Some(n.to_string()),
                            _ => None,
                        })
                        .or_else(|| self.message_id.take());
                    self.mode = Mode::Buffered;
                    self.partial = true;
                    self.continuation = true;
                    self.strikes = 0;
                    self.next_at = 0.;
                    return if finalize {
                        Delivery::Failed
                    } else {
                        Delivery::Buffered
                    };
                }
            }
            self.ceiling.note_unknown();
            self.uncertain = true;
            return Delivery::Uncertain;
        }
        if result["success"] != true || raw["edit_skipped"] == true {
            if is_flood_error(&result) {
                self.strikes = self.strikes.saturating_add(1);
                if matches!(action, Action::Edit | Action::Draft | Action::Native) {
                    self.interval = (self.interval * 2.)
                        .min(10.)
                        .max(result["retry_after"].as_f64().unwrap_or(0.).min(30.));
                    if self.strikes < 3 {
                        self.next_at = now + self.interval;
                        return Delivery::RetryAt(self.next_at);
                    }
                } else if self.strikes == 1 {
                    if let Some(delay) = fallback_flood_retry_delay(&result, 5.) {
                        self.next_at = now + delay;
                        return Delivery::RetryAt(self.next_at);
                    }
                }
            }
            return Delivery::Failed;
        }
        self.strikes = 0;
        self.next_at = now + self.interval;
        if action == Action::RemovePreview {
            self.reset_segment();
            return Delivery::Sent;
        }
        if action != Action::Draft {
            if action != Action::Edit || !result["message_id"].is_null() {
                self.ceiling.observe(&result);
            }
            if let Some(v) = result["message_id"]
                .as_str()
                .filter(|s| !s.is_empty() && *s != "__no_edit__")
            {
                self.message_id = Some(v.to_owned());
            } else if let Some(n) = result["message_id"].as_i64() {
                self.message_id = Some(n.to_string());
            } else if action == Action::Send && !finalize {
                self.mode = Mode::Buffered;
            }
        }
        self.continuation |= finalize;
        self.preview = text.to_owned();
        Delivery::Sent
    }
}

pub const MAX_EDIT_BACKOFF_SECS: f64 = 30.0;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Raw {
        delivered_message_ids,
        delivered_prefix,
        message_ids,
        partial_overflow,
    }
    RawResponse {
        ambiguous,
        delivered_prefix,
        delivery_uncertain,
        last_message_id,
        partial_overflow,
        skipped,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Params {
        metadata ["metadata"],
    }
}

crate::native::inputs::assign! {
    Kwargs {
        set_metadata ["metadata"],
    }
}

crate::native::inputs::checks! {
    RawResponse {
        has_delivery_uncertain ["delivery_uncertain"] truthy,
    }
}
