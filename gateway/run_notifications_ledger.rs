//! Durable delegation delivery uses the worker's existing ownership, epoch and receipt checks.
use crate::persistence::{
    sqlite::workers::_gateway::persist_worker_delegation, workers::executions::WorkerOperation,
};
use rusqlite::Connection;
use serde_json::json;
use std::{
    sync::{Arc, Condvar, Mutex},
    time::Duration,
};

pub const CANCEL_LAND_TIMEOUT: Duration = Duration::from_secs(5);
pub const WATCHER_WAIT: Duration = Duration::from_secs(1);
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Action {
    Claim,
    Complete,
    Drop,
    Release,
    Defer,
}
#[derive(Clone, Debug)]
pub struct Claim {
    pub delegation_id: String,
    pub claim_id: String,
}

pub fn persist(
    db: &mut Connection,
    op: &WorkerOperation,
    action: Action,
    c: &Claim,
) -> Result<bool, &'static str> {
    if c.claim_id.is_empty() || c.delegation_id.is_empty() {
        return Err("invalid_claim");
    }
    let name = match action {
        Action::Claim => "delegation.claim",
        Action::Complete => "delegation.ack",
        Action::Drop => "delegation.drop",
        Action::Release => "delegation.release",
        Action::Defer => "delegation.defer",
    };
    let value = persist_worker_delegation(
        db,
        op,
        name,
        &json!({"delegation_id":c.delegation_id,"claim_id":c.claim_id}),
    )
    .map_err(|_| "delegation_receipt_refused")?;
    value["value"]
        .as_bool()
        .or_else(|| value.as_bool())
        .ok_or("invalid_receipt")
}

/// Each call must allocate a distinct worker receipt for its operation.
pub fn claim_siblings(
    items: impl IntoIterator<Item = Claim>,
    mut apply: impl FnMut(Action, &Claim) -> Result<bool, String>,
) -> Result<Vec<Claim>, String> {
    let mut claimed = Vec::new();
    for item in items {
        match apply(Action::Claim, &item) {
            Ok(true) => claimed.push(item),
            Ok(false) => {}
            Err(mut e) => {
                for prior in &claimed {
                    if !matches!(apply(Action::Defer, prior), Ok(true)) {
                        e.push_str(" (defer pending)");
                    }
                }
                return Err(e);
            }
        }
    }
    Ok(claimed)
}

#[derive(Default)]
struct State {
    landed: Option<Claim>,
    cancelled: bool,
    deferred: bool,
}
#[derive(Clone, Default)]
pub struct LateClaim(Arc<Mutex<State>>);
impl LateClaim {
    /// The caller getting Some owns the one compensating defer, outside the mutex.
    fn change(&self, claim: Option<Claim>, cancelled: bool) -> Option<Claim> {
        let mut s = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if s.landed.is_none() {
            s.landed = claim;
        }
        s.cancelled |= cancelled;
        if s.cancelled && !s.deferred && s.landed.as_ref().is_some_and(|c| !c.claim_id.is_empty()) {
            s.deferred = true;
            return s.landed.take();
        }
        None
    }
    pub fn landed(&self, c: Claim) -> Option<Claim> {
        self.change(Some(c), false)
    }
    pub fn give_up(&self) -> Option<Claim> {
        self.change(None, true)
    }
}

#[derive(Default, Clone)]
pub struct Operations(Arc<(Mutex<[usize; 2]>, Condvar)>);
struct Guard(Operations, usize);
impl Drop for Guard {
    fn drop(&mut self) {
        let (lock, cv) = self.0 .0.as_ref();
        let mut n = lock.lock().unwrap_or_else(|e| e.into_inner());
        n[self.1] -= 1;
        cv.notify_all();
    }
}
impl Operations {
    pub fn submit<T: Send + 'static>(
        &self,
        sweep: bool,
        job: impl FnOnce() -> T + Send + 'static,
    ) -> std::io::Result<std::thread::JoinHandle<T>> {
        let lane = sweep as usize;
        {
            let mut n = self.0 .0.lock().unwrap_or_else(|e| e.into_inner());
            if n[lane] >= [4, 1][lane] {
                return Err(std::io::ErrorKind::WouldBlock.into());
            }
            n[lane] += 1;
        }
        let guard = Guard(self.clone(), lane);
        std::thread::Builder::new()
            .name(
                if sweep {
                    "orphan-sweep"
                } else {
                    "delegation-ledger"
                }
                .into(),
            )
            .spawn(move || {
                let _guard = guard;
                job()
            })
    }
    pub fn quiesce(&self, timeout: Duration) -> usize {
        let (lock, cv) = self.0.as_ref();
        let n = lock.lock().unwrap_or_else(|e| e.into_inner());
        let (left, _) = cv
            .wait_timeout_while(n, timeout, |n| n[0] + n[1] > 0)
            .unwrap_or_else(|e| e.into_inner());
        left[0] + left[1]
    }
}

pub const CANCEL_LAND_TIMEOUT_S: f64 = 5.0;
pub const WATCHER_WAIT_S: f64 = 1.0;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Evt {
        watch_next_retry_at ["_watch_next_retry_at"] => 0,
    }
}
