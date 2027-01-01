//! Per-profile, per-job batching. The caller drives deadlines and explicitly starts runs.
use super::webhook_replay;
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    path::Path,
};
pub type Key = (String, String);
pub fn batch_key(profile: Option<&str>, job: &str) -> Key {
    (profile.unwrap_or_default().to_owned(), job.to_owned())
}
pub struct QueuedEvent {
    pub delivery_id: String,
    pub route_name: String,
    pub event_type: String,
    pub prompt: String,
}
#[derive(Clone, Copy)]
pub struct Settings {
    window: f64,
    max_wait: f64,
    max_events: usize,
}
pub(super) fn durations(v: &Value) -> Result<(f64, f64), &'static str> {
    let read = |k: &str, d: f64| {
        if v[k].is_null() {
            Ok(d)
        } else {
            v[k].as_f64()
                .filter(|s| s.is_finite() && *s > 0.0)
                .ok_or("expected a positive interval")
        }
    };
    Ok((
        read("window_seconds", 30.0)?,
        read("max_wait_seconds", 300.0)?,
    ))
}
pub fn validate_batch_config(route: &Value) -> Result<Option<Settings>, &'static str> {
    let batch = &route["batch"];
    if batch.is_null() {
        return Ok(None);
    }
    if !batch.is_object()
        || route["cron_job"]
            .as_str()
            .is_none_or(|s| s.trim().is_empty())
    {
        return Err("batch requires a cron job");
    }
    let (window, max_wait) = durations(batch)?;
    let max_events = if batch["max_events"].is_null() {
        20
    } else {
        batch["max_events"]
            .as_u64()
            .filter(|n| (1..=200).contains(n))
            .ok_or("max_events must be in 1..=200")? as usize
    };
    Ok(Some(Settings {
        window,
        max_wait,
        max_events,
    }))
}
struct Batch {
    first: f64,
    due: f64,
    events: Vec<QueuedEvent>,
    ready: bool,
}
#[derive(Default)]
pub struct CronEventBatcher {
    pending: BTreeMap<Key, Batch>,
    running: BTreeSet<Key>,
}
pub enum Added {
    Queued,
    Duplicate,
    Full,
}
impl CronEventBatcher {
    pub fn status(&self, key: &Key) -> Value {
        let ids: Vec<_> = self
            .pending
            .get(key)
            .into_iter()
            .flat_map(|b| b.events.iter().map(|e| &e.delivery_id))
            .collect();
        json!({"pending":ids.len(),"delivery_ids":ids,"running":self.running.contains(key)})
    }
    pub fn add(&mut self, key: Key, event: QueuedEvent, settings: Settings, now: f64) -> Added {
        let batch = self.pending.entry(key).or_insert_with(|| Batch {
            first: now,
            due: now,
            events: vec![],
            ready: false,
        });
        if batch
            .events
            .iter()
            .any(|e| e.route_name == event.route_name && e.delivery_id == event.delivery_id)
        {
            return Added::Duplicate;
        }
        if batch.events.len() >= settings.max_events {
            return Added::Full;
        }
        batch.events.push(event);
        batch.ready |= batch.events.len() >= settings.max_events;
        batch.due = (now + settings.window).min(batch.first + settings.max_wait);
        Added::Queued
    }
    pub fn take_due(&mut self, key: &Key, now: f64, flush: bool) -> Option<Vec<QueuedEvent>> {
        let batch = self.pending.get_mut(key)?;
        batch.ready |= flush || now >= batch.due;
        if !batch.ready || !self.running.insert(key.clone()) {
            return None;
        }
        self.pending.remove(key).map(|b| b.events)
    }
    pub fn finish(&mut self, key: &Key, now: f64) -> Option<Vec<QueuedEvent>> {
        if !self.running.remove(key) {
            return None;
        }
        self.take_due(key, now, false)
    }
    pub fn flush_all(&mut self) -> Vec<(Key, Vec<QueuedEvent>)> {
        let keys: Vec<_> = self.pending.keys().cloned().collect();
        keys.into_iter()
            .filter_map(|key| self.take_due(&key, 0.0, true).map(|events| (key, events)))
            .collect()
    }
}
pub fn release_unclaimed(home: &Path, events: &[QueuedEvent]) -> io::Result<()> {
    let mut routes: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    for e in events {
        routes
            .entry(&e.route_name)
            .or_default()
            .push(e.delivery_id.clone())
    }
    for (route, ids) in routes {
        webhook_replay::release(home, route, &ids)?
    }
    Ok(())
}
pub fn batch_context(events: &[QueuedEvent], limit: usize) -> String {
    if let [event] = events {
        return format!(
            "This run was triggered by webhook event '{}' on route '{}' (not the schedule).\n\n{}",
            event.event_type, event.route_name, event.prompt
        );
    }
    let n = events.len();
    let mut sizes: Vec<_> = events.iter().map(|e| e.prompt.chars().count()).collect();
    sizes.sort_unstable();
    let (mut left, mut share) = (limit, limit);
    for (i, size) in sizes.into_iter().enumerate() {
        share = left / (n - i);
        left -= share.min(size)
    }
    let mut parts=vec![format!("This run was triggered by {n} webhook events (not the schedule), queued together for one run. Handle every one of them.")];
    for (i, e) in events.iter().enumerate() {
        parts.push(format!(
            "### Event {} of {n}: '{}' on route '{}' (delivery {})\n{}",
            i + 1,
            e.event_type,
            e.route_name,
            e.delivery_id,
            e.prompt.chars().take(share).collect::<String>()
        ))
    }
    parts.join("\n\n")
}

crate::hermes_cli::config::readers! {
    Settings {
        max_events,
        window_seconds,
        max_wait_seconds,
    }
    RouteConfig {
        batch,
    }
}

crate::native::inputs::fields! {
    Payload {
        action => "status",
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    State {
        full,
    }
}

pub const DEFAULT_WINDOW_SECONDS: f64 = 30.0;
pub const DEFAULT_MAX_WAIT_SECONDS: f64 = 300.0;
pub const DEFAULT_MAX_EVENTS: usize = 20;
pub const MAX_EVENTS_CEILING: usize = 200;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Route {
        batch,
        cron_job,
    }
}

crate::native::inputs::required! {
    RouteConfig {
        batch,
        cron_job,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Batch {
        max_events,
    }
    RouteConfig {
        batch,
    }
    Settings {
        max_events,
        max_wait_seconds,
        window_seconds,
    }
}

crate::native::inputs::checks! {
    Route {
        has_cron_job ["cron_job"] truthy,
    }
    State {
        has_full ["full"] truthy,
    }
}
