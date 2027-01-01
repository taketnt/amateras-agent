//! Explicit Gateway fire admission. No process launch or delivery takes place here.
use crate::cron::{constants::FIRE_CLAIM_TTL_SECONDS, executions::Ledger, jobs::CronStore};
use serde_json::{json, Value};
use std::{
    path::Path,
    sync::atomic::{AtomicUsize, Ordering},
    time::Duration,
};
pub const FIRE_VERB: &str = "cron-fire";
pub const RUN_NOW_VERB: &str = "cron-run-now";
pub const FIRE_STARTUP_WAIT_SECONDS: u64 = 7;
static IN_FLIGHT: AtomicUsize = AtomicUsize::new(0);
pub fn admissions_in_flight() -> usize {
    IN_FLIGHT.load(Ordering::Acquire)
}
struct Reservation;
impl Reservation {
    fn reserve() -> Self {
        IN_FLIGHT.fetch_add(1, Ordering::AcqRel);
        Self
    }
}
impl Drop for Reservation {
    fn drop(&mut self) {
        IN_FLIGHT.fetch_sub(1, Ordering::AcqRel);
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Startup {
    Ready,
    Wait,
    Unavailable,
}
pub fn startup_verdict(
    running: bool,
    draining: bool,
    provider_ready: bool,
    elapsed: Duration,
) -> Startup {
    if draining {
        Startup::Unavailable
    } else if running && provider_ready {
        Startup::Ready
    } else if elapsed >= Duration::from_secs(FIRE_STARTUP_WAIT_SECONDS) {
        Startup::Unavailable
    } else {
        Startup::Wait
    }
}
/// The caller binds one immutable profile, its live SQLite ledger and the matching
/// cron store together. Verification must authorize this exact profile, job and occurrence.
pub trait Authority {
    fn verify_fire(
        &mut self,
        profile: &Path,
        job: &str,
        occurrence: Option<&str>,
        token: &str,
    ) -> bool;
    fn approve_manual(&mut self, profile: &Path, job: &str, force: bool) -> bool;
}
pub struct Scheduler<'a> {
    pub home: &'a Path,
    pub store: &'a CronStore,
    pub ledger: &'a Ledger,
    pub owner: &'a str,
    pub sessions_only: bool,
    pub in_process: bool,
    pub paused: bool,
    pub startup: Startup,
    pub supports_force: bool,
}
#[must_use]
pub struct Admission<'a> {
    store: &'a CronStore,
    claimed: Option<Value>,
    _reservation: Reservation,
}
impl Admission<'_> {
    pub fn job(&self) -> Option<&Value> {
        self.claimed.as_ref()
    }
    /// The scheduler must accept ownership before consuming the claim.
    pub fn handoff(mut self) -> Option<Value> {
        self.claimed.take()
    }
    pub fn release(mut self) -> Result<bool, String> {
        let Some(job) = self.claimed.as_ref() else {
            return Ok(false);
        };
        let released = self.store.release_unstarted_claim(job)?;
        self.claimed = None;
        Ok(released)
    }
}
impl Drop for Admission<'_> {
    fn drop(&mut self) {
        if let Some(job) = self.claimed.take() {
            let _ = self.store.release_unstarted_claim(&job);
        }
    }
}
pub struct Answer<'a> {
    pub response: Value,
    pub admission: Option<Admission<'a>>,
}
fn answer<'a>(status: u16, body: Value) -> Answer<'a> {
    Answer {
        response: json!({"status":status,"body":body}),
        admission: None,
    }
}
impl<'a> Scheduler<'a> {
    pub fn admit(&self, verb: &str, params: &Value, authority: &mut impl Authority) -> Answer<'a> {
        let manual = match verb {
            RUN_NOW_VERB => true,
            FIRE_VERB => false,
            _ => return answer(400, json!({"error":"unknown cron verb"})),
        };
        let job = params["job_id"].as_str().unwrap_or_default();
        let error = |status, reason: &str| -> Answer<'a> {
            answer(status, json!({"error":reason,"job_id":job}))
        };
        if !params["home"].is_null()
            && !params["home"]
                .as_str()
                .is_some_and(|s| s.is_empty() || Path::new(s) == self.home)
        {
            return error(503, "profile not served by this gateway");
        }
        if !manual && self.sessions_only {
            return error(409, "this gateway serves sessions only");
        }
        if manual && job.trim().is_empty() {
            return error(400, "missing job_id");
        }
        let guard = Reservation::reserve();
        if self.startup != Startup::Ready {
            return error(503, "gateway not ready");
        }
        if !manual && self.in_process {
            return answer(200, json!({"status":"gone","job_id":job}));
        }
        let force = manual && params["force"] == true;
        let occurrence = if manual {
            None
        } else {
            params["fire_at"].as_str()
        };
        if !manual {
            if !params["fire_at"].is_null() && occurrence.is_none() {
                return error(400, "invalid occurrence");
            }
            if !params["token"].as_str().is_some_and(|s| {
                !s.is_empty() && authority.verify_fire(self.home, job, occurrence, s)
            }) {
                return answer(401, json!({"error":"invalid fire token"}));
            }
            if job.trim().is_empty() {
                return error(400, "missing job_id");
            }
        } else if !authority.approve_manual(self.home, job, force) {
            return error(403, "manual fire denied");
        }
        if self.paused {
            return error(503, "Amateras is paused (ESTOP)");
        }
        if force && !self.supports_force {
            return error(409, "atomic forced firing unsupported");
        }
        let duplicate = || {
            if manual {
                answer(200, json!({"claimed":false,"job_id":job}))
            } else {
                answer(200, json!({"status":"duplicate","job_id":job}))
            }
        };
        match self.ledger.live_inflight_execution(job) {
            Ok(Some(_)) => return duplicate(),
            Err(_) => return error(503, "execution ledger unavailable"),
            _ => {}
        }
        let snapshot = match self.store.get_job(job) {
            Ok(Some(v)) if v["id"] == job => v,
            Ok(_) => return duplicate(),
            Err(_) => return error(503, "cron store unavailable"),
        };
        let claimed = match self.store.claim_job_for_fire_with_options(
            &snapshot,
            self.owner,
            FIRE_CLAIM_TTL_SECONDS as f64,
            force,
            manual && !force,
            occurrence,
        ) {
            Ok(Some(value)) => value,
            Ok(None) => return duplicate(),
            Err(_) => return error(503, "cron admission failed"),
        };
        let body = if manual {
            json!({"claimed":true,"job_id":job})
        } else {
            json!({"status":"accepted","job_id":job})
        };
        Answer {
            response: json!({"status":202,"body":body}),
            admission: Some(Admission {
                store: self.store,
                claimed: Some(claimed),
                _reservation: guard,
            }),
        }
    }
}

crate::native::inputs::fields! {
    Params {
        fire_at,
        force,
        home,
        job_id,
    }
}

pub const POLL_SECONDS: f64 = 0.1;

crate::native::inputs::required! {
    Handoff {
        detached,
    }
    Params {
        home,
    }
}

crate::native::inputs::assign! {
    Handoff {
        set_detached ["detached"] => true,
    }
}

crate::native::inputs::checks! {
    Params {
        force_is_true ["force"] eq => true,
    }
}
