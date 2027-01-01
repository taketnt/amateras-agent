//! Keep the newest event for a resolved route key, retaining superseded receipts.
use super::webhook_batch::durations;
use serde_json::Value;
use std::collections::BTreeMap;
pub struct Coalesce {
    key: String,
    window: f64,
    max_wait: f64,
}
pub fn validate_coalesce_config(route: &Value) -> Result<Option<Coalesce>, &'static str> {
    let c = &route["coalesce"];
    if c.is_null() {
        return Ok(None);
    }
    if route["deliver_only"] == true || route["cron_job"].as_str().is_some_and(|s| !s.is_empty()) {
        return Err("coalescing requires agent mode");
    }
    let key = c["key"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or("coalesce key missing")?;
    let (window, max_wait) = durations(c)?;
    Ok(Some(Coalesce {
        key: if key.contains('{') {
            key.into()
        } else {
            format!("{{{key}}}")
        },
        window,
        max_wait,
    }))
}
pub struct Event {
    pub route: String,
    pub event_type: String,
    pub delivery_id: String,
    pub payload: Value,
    pub prompt: String,
    pub dispatch: Value,
}
pub struct PendingEvent {
    pub event: Event,
    pub superseded: Vec<String>,
    pub first_at: f64,
    pub due: f64,
}
impl PendingEvent {
    pub fn prompt_with_note(&self) -> String {
        if self.superseded.is_empty() {
            return self.event.prompt.clone();
        }
        format!("{}\n\n(Note: {} webhook events for this item arrived in quick succession and were coalesced — this is the most recent one; earlier events are superseded.)",self.event.prompt,self.superseded.len()+1)
    }
}
#[derive(Default)]
pub struct WebhookCoalescer {
    pending: BTreeMap<(String, String), PendingEvent>,
}
impl WebhookCoalescer {
    /// An unresolved template returns its event for immediate handling.
    pub fn enqueue(
        &mut self,
        settings: &Coalesce,
        event: Event,
        now: f64,
        render: impl FnOnce(&str, &Event) -> String,
    ) -> Option<Event> {
        let rendered = render(&settings.key, &event);
        if rendered.split('{').skip(1).any(|tail| {
            tail.split_once('}').is_some_and(|(name, _)| {
                !name.is_empty()
                    && name
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.'))
            })
        }) {
            return Some(event);
        }
        let key = (event.route.clone(), rendered);
        let (mut first_at, mut superseded) = (now, Vec::new());
        if let Some(prev) = self.pending.remove(&key) {
            first_at = prev.first_at;
            superseded = prev.superseded;
            superseded.push(prev.event.delivery_id)
        }
        let due = (now + settings.window).min(first_at + settings.max_wait);
        self.pending.insert(
            key,
            PendingEvent {
                event,
                first_at,
                superseded,
                due,
            },
        );
        None
    }
    pub fn take_due(&mut self, now: f64) -> Vec<PendingEvent> {
        let keys: Vec<_> = self
            .pending
            .iter()
            .filter(|(_, e)| now >= e.due)
            .map(|(k, _)| k.clone())
            .collect();
        keys.iter().filter_map(|k| self.pending.remove(k)).collect()
    }
    pub fn flush(&mut self) -> Vec<PendingEvent> {
        std::mem::take(&mut self.pending).into_values().collect()
    }
}

crate::native::patterns::compiled!(PLACEHOLDER_PATTERN, r#"\{[a-zA-Z0-9_.]+\}"#);

pub const DEFAULT_WINDOW_SECONDS: f64 = 30.0;
pub const DEFAULT_MAX_WAIT_SECONDS: f64 = 300.0;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Route {
        coalesce,
    }
}

crate::native::inputs::required! {
    Coalesce {
        key,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Coalesce {
        key,
    }
}
