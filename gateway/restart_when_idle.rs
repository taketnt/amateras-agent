//! Restart decision and ingress barrier. Process supervision stays with the host.
use super::run_watchers_idle::Buffers;
use crate::terminal_backends::process_registry::Checkpoint;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet, HashSet};

pub const POLL_S: f64 = 0.1;
pub const STATUS_EVERY_S: f64 = 30.;

fn route(record: &Value, unit: &mut Value) {
    let parent = record["parent_session_id"]
        .as_str()
        .filter(|s| !s.is_empty());
    let key = record["session_key"].as_str().filter(|s| !s.is_empty());
    unit["session"] = json!(parent.or(key));
    if parent.is_some() {
        unit["parent_session_id"] = json!(parent);
    }
    if key.is_some() {
        unit["route"] = json!(key);
    }
}
fn elapsed(now: f64, start: f64) -> Value {
    json!(((now - start) * 10.).round_ties_even() / 10.)
}

pub fn delegation_units(records: &[Value], now: f64) -> Vec<Value> {
    records.iter().filter(|r|matches!(r["status"].as_str(),Some("running"|"stalling"|"finalizing")))
        .map(|r|{
            let goal:String=r["goal"].as_str().unwrap_or("").chars().take(80).collect();
            let mut unit=json!({"kind":"delegation","delegation_id":r["delegation_id"],"goal":goal,"pid":std::process::id()});
            route(r,&mut unit);
            if let Some(path)=r["profile_home"].as_str().filter(|s|!s.is_empty()){unit["profile_home"]=json!(path);}
            if let Some(start)=r["dispatched_at"].as_f64().filter(|t|*t!=0.){unit["elapsed_s"]=elapsed(now,start);}
            unit
        }).collect()
}

pub fn process_units(
    watched: &BTreeSet<String>,
    registry: &BTreeMap<String, Checkpoint>,
    now: f64,
) -> Vec<Value> {
    watched
        .iter()
        .map(|id| {
            let mut unit = json!({"kind":"process","process_id":id});
            if let Some(p) = registry.get(id) {
                unit["pid"] = json!(p.key.pid);
                unit["command"] = json!(p.command.chars().take(80).collect::<String>());
                unit["session"] =
                    json!((!p.owner.session_key.is_empty()).then_some(&p.owner.session_key));
                unit["exited"] = json!(!p.running());
                if p.started_at > 0 {
                    unit["elapsed_s"] = elapsed(now, p.started_at as f64);
                }
            }
            unit
        })
        .collect()
}

pub fn queued_notice_units(queued: &[Value], delivering: &[Value]) -> Vec<Value> {
    queued
        .iter()
        .chain(delivering)
        .filter(|e| e["type"] == "async_delegation" && e["_no_transport"] != true)
        .map(|e| {
            let id = e["delegation_id"]
                .as_str()
                .filter(|s| !s.is_empty())
                .or_else(|| e["session_id"].as_str());
            let mut unit = json!({"kind":"notice","type":"async_delegation","id":id});
            route(e, &mut unit);
            unit
        })
        .collect()
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Adapter {
    pub profile: Option<String>,
    pub id: String,
    pub generation: u64,
}

#[derive(Default)]
pub struct Ingress {
    pub adapters: Vec<Adapter>,
    pub recovering: bool,
    pub stopping: bool,
    pub forced: bool,
    pub admitted: HashSet<String>,
    pub buffers: Buffers,
    pub awaitable_work_count: usize,
    pub background_units: Vec<Value>,
}
impl Ingress {
    pub fn idle(&self) -> bool {
        self.awaitable_work_count == 0 && self.background_units.is_empty()
    }
    fn dispatch_busy(&self) -> bool {
        self.buffers
            .pending_messages
            .iter()
            .chain(&self.buffers.active_sessions)
            .any(|k| !self.admitted.contains(k))
    }
}

pub trait IngressHost {
    fn snapshot(&self) -> Ingress;
    /// Return false if interrupted by a force signal.
    fn settle(&mut self, adapter: &Adapter) -> Result<bool, String>;
    fn resume(&mut self, adapter: &Adapter) -> Result<(), String>;
}
#[derive(Clone, Copy, Debug)]
pub struct Plan {
    pub detached: bool,
    pub via_service: bool,
}
#[derive(Default)]
pub struct Restart {
    plan: Option<Plan>,
    adopted: Option<Plan>,
    forced: bool,
    pub stopping: bool,
    pub draining: bool,
    pub budgets: (f64, f64),
    prior_budgets: Option<(f64, f64)>,
    retry_at: f64,
    failures: u32,
    settled: Vec<Adapter>,
}
impl Restart {
    pub fn pending(&self) -> Option<Plan> {
        self.plan
    }
    pub fn request_restart(&mut self, plan: Plan) -> bool {
        if self.plan.is_some() || self.stopping || self.draining {
            return false;
        }
        self.plan = Some(plan);
        self.retry_at = 0.;
        self.failures = 0;
        true
    }
    pub fn request_service_restart(&mut self) -> bool {
        if self.stopping || self.draining {
            return false;
        }
        let next = Plan {
            detached: false,
            via_service: true,
        };
        if self.request_restart(next) {
            self.adopted = None;
            return true;
        }
        if self.adopted.is_none() {
            self.adopted = self.plan;
        }
        self.plan = Some(next);
        true
    }
    pub fn force_restart(&mut self, plan: Plan) -> bool {
        if self.stopping {
            return false;
        }
        self.forced = true;
        self.prior_budgets.get_or_insert(self.budgets);
        self.budgets = (0., 0.);
        self.plan = Some(plan);
        true
    }
    pub fn cancel_update_pause(&mut self) -> Value {
        if self.plan.is_none() || self.stopping || self.draining {
            return json!({"cancelled":false,"plan_restored":false});
        }
        if let Some(prior) = self.adopted.take() {
            self.plan = Some(prior);
            return json!({"cancelled":false,"plan_restored":true});
        }
        self.plan = None;
        self.forced = false;
        if let Some(b) = self.prior_budgets.take() {
            self.budgets = b;
        }
        json!({"cancelled":true,"plan_restored":false})
    }

    pub fn resume_settled(&mut self, host: &mut impl IngressHost) -> Result<(), String> {
        if self.stopping || host.snapshot().stopping {
            return Ok(());
        }
        let mut failure = None;
        self.settled.retain(|a| match host.resume(a) {
            Ok(()) => false,
            Err(e) => {
                failure = Some(e);
                true
            }
        });
        self.draining = false;
        failure.map_or(Ok(()), Err)
    }
    fn barrier(
        &mut self,
        host: &mut impl IngressHost,
        adapters: &[Adapter],
    ) -> Result<bool, String> {
        for adapter in adapters {
            if !host.settle(adapter)? {
                return Ok(false);
            }
            self.settled.push(adapter.clone());
        }
        let s = host.snapshot();
        Ok(!s.stopping
            && !s.forced
            && !s.recovering
            && s.adapters.as_slice() == adapters
            && s.idle()
            && !s.buffers.any_buffered_input(&s.admitted))
    }
    /// Returns a plan once. A failed detached launch must call resume_settled.
    pub fn poll(&mut self, now: f64, host: &mut impl IngressHost) -> Result<Option<Plan>, String> {
        if self.stopping || self.draining {
            return Ok(None);
        }
        if !self.settled.is_empty() {
            self.resume_settled(host)?;
        }
        let Some(plan) = self.plan else {
            return Ok(None);
        };
        let s = host.snapshot();
        if s.stopping {
            return Ok(None);
        }
        if self.forced {
            self.draining = true;
            return Ok(Some(plan));
        }
        if s.forced || now < self.retry_at || !s.idle() || s.recovering || s.dispatch_busy() {
            return Ok(None);
        }
        let result = self.barrier(host, &s.adapters);
        if matches!(result, Ok(true)) {
            self.draining = true;
            return Ok(Some(plan));
        }
        if result.is_err() {
            self.retry_at = now + (5. * 2f64.powi(self.failures.min(4) as i32)).min(60.);
            self.failures = self.failures.saturating_add(1);
        }
        self.resume_settled(host)?;
        result.map(|_| None)
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Record {
        delegation_id,
        dispatched_at,
        goal || "",
        parent_session_id,
        profile_home,
        status,
    }
}

pub const BARRIER_RETRY_S: f64 = 5.0;
pub const BARRIER_RETRY_MAX_S: f64 = 60.0;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Evt {
        delegation_id,
        no_transport ["_no_transport"],
        type_field ["type"],
    }
}

crate::native::inputs::required! {
    Evt {
        parent_session_id,
        session_key,
    }
    Record {
        dispatched_at,
        parent_session_id,
        profile_home,
        session_key,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Evt {
        delegation_id_or_session_id ["delegation_id", "session_id"],
        parent_session_id_or_session_key ["parent_session_id", "session_key"],
    }
    Record {
        parent_session_id_or_session_key ["parent_session_id", "session_key"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Evt {
        parent_session_id,
        session_key,
    }
    Record {
        session_key,
    }
}

crate::native::inputs::assign! {
    Unit {
        set_elapsed_s ["elapsed_s"],
        set_parent_session_id ["parent_session_id"],
        set_profile_home ["profile_home"],
        set_route ["route"],
    }
}

crate::native::inputs::checks! {
    Evt {
        type_is_async_delegation ["type"] eq => "async_delegation",
    }
    Record {
        has_dispatched_at ["dispatched_at"] truthy,
        has_parent_session_id ["parent_session_id"] truthy,
        has_profile_home ["profile_home"] truthy,
        has_session_key ["session_key"] truthy,
    }
}
