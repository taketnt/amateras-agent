//! Host-owned work inventory. Tokens release on normal return and unwind.
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
pub const WORK_COUNT_PUBLISH_S: f64 = 0.25;
#[derive(Clone)]
pub enum Work {
    Managed {
        sid: String,
        route: String,
        pid: i64,
        last_frame: Instant,
    },
    Execution {
        sid: String,
        route: String,
        generation: u64,
    },
    Mutation(String),
    SideAgent(String),
    Physical(String),
    OwnerThread(String),
    Retry(String),
    Cron(String),
}
#[derive(Default)]
struct Inner {
    active: BTreeMap<u64, Work>,
    next: u64,
    stopping: bool,
    warmup_cancelled: bool,
    waiting: BTreeSet<String>,
    last_publish: Option<Instant>,
    changed: bool,
}
#[derive(Default, Clone)]
pub struct RuntimeWorkers {
    inner: Arc<Mutex<Inner>>,
    ordered: Arc<Mutex<()>>,
}
pub struct Token {
    inner: Arc<Mutex<Inner>>,
    id: u64,
}
impl Token {
    pub fn id(&self) -> u64 {
        self.id
    }
}
impl Drop for Token {
    fn drop(&mut self) {
        let mut state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        state.active.remove(&self.id);
        state.changed = true;
    }
}
impl RuntimeWorkers {
    fn state(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub fn track(&self, work: Work) -> Result<Token, &'static str> {
        let mut state = self.state();
        if state.stopping {
            return Err("runtime_draining");
        }
        if let Work::Managed { sid, .. } = &work {
            if state
                .active
                .values()
                .any(|w| matches!(w,Work::Managed{sid:s,..} if s==sid))
            {
                return Err("session_busy");
            }
        }
        let id = state
            .next
            .checked_add(1)
            .ok_or("worker_counter_exhausted")?;
        state.next = id;
        state.active.insert(id, work);
        state.changed = true;
        Ok(Token {
            inner: self.inner.clone(),
            id,
        })
    }
    pub fn cancel_turn_warmup(&self) {
        self.state().warmup_cancelled = true;
    }
    pub fn warmup_cancelled(&self) -> bool {
        self.state().warmup_cancelled
    }
    pub fn note_frame(&self, id: u64, at: Instant) {
        if let Some(Work::Managed { last_frame, .. }) = self.state().active.get_mut(&id) {
            *last_frame = (*last_frame).max(at);
        }
    }
    pub fn set_waiting(&self, sid: &str, waiting: bool) {
        let mut state = self.state();
        if waiting {
            state.waiting.insert(sid.into());
        } else {
            state.waiting.remove(sid);
        }
        state.changed = true;
    }
    pub fn wedged_managed_turn_count(&self, now: Instant, timeout: Duration) -> usize {
        let state = self.state();
        state.active.values().filter(|w|matches!(w,Work::Managed{sid,last_frame,..} if !state.waiting.contains(sid)&&now.saturating_duration_since(*last_frame)>=timeout)).count()
    }
    pub fn uncounted_runtime_work_units(
        &self,
        profile: &str,
        pid: i64,
        running: &BTreeSet<String>,
    ) -> Vec<Value> {
        let state = self.state();
        let managed: BTreeSet<_> = state
            .active
            .values()
            .filter_map(|w| match w {
                Work::Managed { sid, .. } => Some(sid.as_str()),
                _ => None,
            })
            .collect();
        let mut units = Vec::new();
        for w in state.active.values() {
            let mut u = match w {
                Work::Managed {
                    sid, route, pid, ..
                } => json!({"kind":"managed","session":sid,"route":route,"pid":pid}),
                Work::Execution { sid, route, .. }
                    if !managed.contains(sid.as_str()) && !running.contains(route) =>
                {
                    json!({"kind":"session","session":sid,"route":route,"pid":pid})
                }
                Work::Mutation(name) => json!({"kind":"mutation","task":name,"pid":pid}),
                Work::SideAgent(name) => json!({"kind":"side_agent","thread":name,"pid":pid}),
                _ => continue,
            };
            if !profile.is_empty() {
                u["profile"] = json!(profile);
            }
            if u["session"]
                .as_str()
                .is_some_and(|s| state.waiting.contains(s))
            {
                u["waiting_for_user"] = json!(true);
            }
            units.push(u);
        }
        units
    }
    pub fn publish_due(&self, now: Instant) -> bool {
        let mut state = self.state();
        if !state.changed
            || state
                .last_publish
                .is_some_and(|t| now.saturating_duration_since(t) < Duration::from_millis(250))
        {
            return false;
        }
        state.changed = false;
        state.last_publish = Some(now);
        true
    }
    pub fn tracked_write<T, U, E: From<&'static str>>(
        &self,
        name: &str,
        ordered: bool,
        write: impl FnOnce() -> Result<T, E>,
        then: impl FnOnce(T) -> Result<U, E>,
        after: impl FnOnce(&U),
        refused: impl FnOnce(&E),
    ) -> Result<U, E> {
        if ordered {
            self.cancel_turn_warmup()
        }
        let _token = self.track(Work::Mutation(name.into()))?;
        let value = {
            let _guard = if ordered {
                Some(
                    self.ordered
                        .lock()
                        .map_err(|_| E::from("write_lock_poisoned"))?,
                )
            } else {
                None
            };
            write()
        };
        let result = match value {
            Ok(v) => then(v)?,
            Err(e) => {
                refused(&e);
                return Err(e);
            }
        };
        after(&result);
        Ok(result)
    }
    pub(crate) fn stopping(&self) -> bool {
        self.state().stopping
    }

    pub fn stop_authority_work(&self) -> BTreeMap<u64, Work> {
        let mut state = self.state();
        state.stopping = true;
        state.warmup_cancelled = true;
        state.active.clone()
    }
    /// Signal and wait via the host, retaining ownership on timeout. No thread is started here.
    pub fn join_authority_work(
        &self,
        timeout: Duration,
        mut poll: impl FnMut(&BTreeMap<u64, Work>, Duration),
    ) -> Result<(), &'static str> {
        let start = Instant::now();
        loop {
            let active = self.stop_authority_work();
            if active.is_empty() {
                return Ok(());
            }
            let left = timeout.saturating_sub(start.elapsed());
            if left.is_zero() {
                return Err("Profile workers did not stop. Ownership retained");
            }
            poll(&active, left.min(Duration::from_millis(50)));
        }
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Unit {
        kind,
        route,
        session,
    }
}

crate::native::inputs::required! {
    Execution {
        execution_generation,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Execution {
        execution_generation,
    }
}

crate::native::inputs::assign! {
    Unit {
        set_profile ["profile"],
        set_route ["route"],
        set_waiting_for_user ["waiting_for_user"] => true,
    }
}

crate::native::inputs::checks! {
    Execution {
        execution_generation_is_not_null ["execution_generation"] ne => null,
    }
}
