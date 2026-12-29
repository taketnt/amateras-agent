//! Prepare from storage outside the route lock, then recheck revisions before publishing.
use super::{
    session_contract::{AuthorityRefusal, SessionRef, SessionResult},
    session_local_recovery::{refusal, LocalRecovery, LocalRoutes, Prepared, RouteProof},
};
use crate::persistence::{
    authority::{
        admissions::{AdmissionRepository, AdmissionStatus},
        bindings::SessionBindingRepository,
    },
    conversation::sessions::SessionRepository,
    core::{fences::AuthorityEpoch, identity::SessionId},
};
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    time::Duration,
};
pub const REPREPARE_DELAYS_MS: [u64; 4] = [0, 500, 2000, 5000];
pub fn reprepare_delay(attempt: usize) -> Duration {
    Duration::from_millis(REPREPARE_DELAYS_MS[attempt.min(3)])
}
#[derive(Clone, Default)]
pub struct StartupState {
    pub adapter_generation: Option<u64>,
    pub stopping: bool,
    pub viewer_revision: HashMap<String, u64>,
    pub close_revision: HashMap<String, u64>,
    pub subscribers: HashSet<String>,
    pub orphan_closes: HashSet<String>,
}
pub struct StartupBundle {
    before: StartupState,
    prepared: Vec<StartupSession>,
    pub paused: Vec<(String, AuthorityRefusal)>,
}
struct StartupSession {
    item: Prepared,
    proof: RouteProof,
    revision: Option<u64>,
    pending: bool,
    unknown: bool,
}
pub enum StartupAction {
    Schedule(SessionRef),
    ForgetClose(String, Value),
    ResumeClose(String, Value),
    OrphanClose(String, Duration),
}
pub enum Publication {
    Stopped,
    Reprepare,
    Ready {
        published: Vec<SessionRef>,
        actions: Vec<StartupAction>,
        paused: Vec<(String, AuthorityRefusal)>,
    },
}
pub fn prepare<B: SessionBindingRepository, S: SessionRepository>(
    recovery: &LocalRecovery<'_, B, S>,
    routes: &LocalRoutes,
    state: &StartupState,
    admissions: &impl AdmissionRepository,
    catch_up: Option<AuthorityEpoch>,
    restore_policy: impl Fn(&Value) -> SessionResult<Value>,
) -> SessionResult<StartupBundle> {
    let mut bundle = StartupBundle {
        before: state.clone(),
        prepared: vec![],
        paused: vec![],
    };
    if state.stopping {
        return Ok(bundle);
    }
    for sid in recovery.local_receipt_ids()? {
        let prepare_one = |sid: &SessionId| -> SessionResult<StartupSession> {
            let item = recovery.prepare_local_session(sid, catch_up, &restore_policy)?;
            let proof =
                recovery.prove_route(&item.binding, routes.entries.get(&item.binding.route))?;
            let pending = admissions.list(&sid.0, true).map_err(refusal)?;
            Ok(StartupSession {
                item,
                proof,
                revision: routes.revision.get(&sid.0).copied(),
                pending: !pending.is_empty(),
                unknown: pending
                    .iter()
                    .any(|row| row.status == AdmissionStatus::Unknown),
            })
        };
        match prepare_one(&sid) {
            Ok(item) => bundle.prepared.push(item),
            Err(e) => bundle.paused.push((sid.0, e)),
        }
    }
    Ok(bundle)
}
pub fn publish(
    routes: &mut LocalRoutes,
    state: &StartupState,
    bundle: StartupBundle,
    schedule: bool,
    closes: &HashMap<String, Value>,
    delays: &HashMap<String, Duration>,
) -> Publication {
    let StartupBundle {
        before,
        prepared,
        mut paused,
    } = bundle;
    if state.stopping
        || state.adapter_generation != before.adapter_generation
        || state.adapter_generation.is_none()
    {
        return Publication::Stopped;
    }
    if prepared
        .iter()
        .any(|s| !s.proof.current(routes.entries.get(&s.item.binding.route)))
    {
        return Publication::Reprepare;
    }
    let mut actions = vec![];
    let mut published = vec![];
    for s in prepared {
        let sid = s.item.binding.session_id.0.clone();
        if s.revision.is_some() && routes.revision.get(&sid).copied() != s.revision {
            continue;
        }
        let target = match routes.publish_local_session(s.item, s.proof, true) {
            Ok(target) => target,
            Err(e) => {
                paused.push((sid, e));
                continue;
            }
        };
        published.push(target.clone());
        if !schedule || s.unknown {
            continue;
        }
        if s.pending {
            actions.push(StartupAction::Schedule(target))
        }
        if state.viewer_revision.get(&sid) != before.viewer_revision.get(&sid) {
            continue;
        }
        if let Some(record) = closes.get(&sid) {
            if state.subscribers.contains(&sid) {
                actions.push(StartupAction::ForgetClose(sid, record.clone()))
            } else if state.close_revision.get(&sid) == before.close_revision.get(&sid) {
                actions.push(StartupAction::ResumeClose(sid, record.clone()))
            }
        } else if !state.subscribers.contains(&sid)
            && !state.close_revision.contains_key(&sid)
            && !state.orphan_closes.contains(&sid)
        {
            if let Some(delay) = delays.get(&sid) {
                actions.push(StartupAction::OrphanClose(sid, *delay))
            }
        }
    }
    Publication::Ready {
        published,
        actions,
        paused,
    }
}
pub async fn recover_local_sessions_async<
    F: std::future::Future<Output = SessionResult<Publication>>,
    D: std::future::Future<Output = ()>,
>(
    mut attempt: impl FnMut() -> F,
    mut sleep: impl FnMut(Duration) -> D,
    stopping: impl Fn() -> bool,
) -> SessionResult<Publication> {
    let mut tries = 0usize;
    while !stopping() {
        match attempt().await? {
            Publication::Reprepare => {
                sleep(reprepare_delay(tries)).await;
                tries = tries.saturating_add(1);
            }
            result => return Ok(result),
        }
    }
    Ok(Publication::Stopped)
}
