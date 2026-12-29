//! Transition planning only. The host delivers a localized message to matching profiles.
use crate::cron::store_health::{store_key, StoreDegraded, StoreHealth};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
pub const NOTICE_REPEAT_SECONDS: u64 = 3600;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    Unwritable,
    Recovered,
}
pub struct Notice {
    pub event: Event,
    pub store: PathBuf,
    pub fields: Value,
    serial: u64,
}
impl Notice {
    pub fn matches_home(&self, home: &Path) -> bool {
        store_key(home) == self.store
    }
    pub fn translation_key(&self) -> &'static str {
        match self.event {
            Event::Unwritable => "gateway.cron_store.unwritable",
            Event::Recovered => "gateway.cron_store.recovered",
        }
    }
}
#[derive(Default)]
struct Outage {
    announced: bool,
    pending: Option<(Instant, StoreDegraded)>,
    inflight: Option<u64>,
}
#[derive(Default)]
pub struct Notices {
    outages: BTreeMap<PathBuf, Outage>,
    serial: u64,
}
impl Notices {
    pub fn transition(&mut self, event: Event, record: &StoreDegraded, now: Instant) {
        let entry = self.outages.entry(record.store.clone()).or_default();
        match event {
            Event::Unwritable => {
                entry.pending = if entry.announced && entry.inflight.is_none() {
                    None
                } else {
                    Some((now, record.clone()))
                }
            }
            Event::Recovered => {
                if !entry.announced && entry.inflight.is_none() {
                    entry.pending = None
                } else if entry.pending.is_none() {
                    entry.pending = now
                        .checked_add(Duration::from_secs(NOTICE_REPEAT_SECONDS))
                        .map(|due| (due, record.clone()))
                }
            }
        }
    }
    /// Call with the current health snapshot to suppress stale boot replays and flapping recoveries.
    pub fn due(&mut self, health: &StoreHealth, now: Instant) -> Vec<Notice> {
        let mut notices = vec![];
        for (path, state) in &mut self.outages {
            if state.inflight.is_some() || state.pending.as_ref().is_none_or(|(due, _)| *due > now)
            {
                continue;
            }
            let Some((_, record)) = state.pending.take() else {
                continue;
            };
            let degraded = health.degraded_record(path).is_some();
            let event = match (degraded, state.announced) {
                (true, false) => Event::Unwritable,
                (false, true) => Event::Recovered,
                _ => continue,
            };
            self.serial = self.serial.wrapping_add(1);
            state.inflight = Some(self.serial);
            notices.push(Notice {
                event,
                store: path.clone(),
                fields: record.notice_fields(),
                serial: self.serial,
            })
        }
        notices
    }
    pub fn acknowledge(&mut self, notice: &Notice, delivered: bool) -> bool {
        let Some(state) = self.outages.get_mut(&notice.store) else {
            return false;
        };
        if state.inflight != Some(notice.serial) {
            return false;
        }
        state.inflight = None;
        if delivered {
            state.announced = notice.event == Event::Unwritable
        }
        true
    }
}
pub fn install_cron_store_notices(health: &StoreHealth) -> Arc<Mutex<Notices>> {
    let notices = Arc::new(Mutex::new(Notices::default()));
    let listener = Arc::clone(&notices);
    health.set_transition_listener(Some(Arc::new(move |event, record| {
        let kind = match event {
            "unwritable" => Event::Unwritable,
            "recovered" => Event::Recovered,
            _ => return,
        };
        if let Ok(mut state) = listener.lock() {
            state.transition(kind, record, Instant::now())
        }
    })));
    let replay = health.degraded_records();
    if let Ok(mut state) = notices.lock() {
        for record in replay {
            state.transition(Event::Unwritable, &record, Instant::now())
        }
    }
    notices
}
