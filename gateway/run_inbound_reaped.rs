//! Heal a stale running slot only if the durable session is ended and ownership is unchanged.
use super::{
    session_state::SessionState,
    turn_executor::{ExecutorError, Task},
    turn_setup_io::{GatewayPool, GatewayPools},
};
use crate::persistence::{conversation::sessions::SessionRepository, core::identity::SessionId};
pub const EVICTION_REASON: &str = "reaped_session_eviction";
pub fn reaped_session_id(store: &impl SessionRepository, sid: &str) -> Option<String> {
    if sid.is_empty() {
        return None;
    }
    let row = store.get(SessionId(sid.into())).ok()??;
    (row.session_id.0 == sid && row.ended_at.is_some()).then_some(row.session_id.0)
}
#[derive(Clone, PartialEq, Eq)]
pub struct RunningSlot {
    pub key: String,
    pub sid: String,
    pub generation: u64,
    /// Stable host-issued identities, changed when the state or agent is replaced.
    pub state_identity: u64,
    pub agent_identity: u64,
}
impl RunningSlot {
    pub fn snapshot(
        state: &SessionState,
        key: &str,
        sid: &str,
        state_identity: u64,
        agent_identity: u64,
    ) -> Option<Self> {
        state.turn.agent.as_ref()?;
        if key.is_empty() || sid.is_empty() {
            return None;
        }
        Some(Self {
            key: key.into(),
            sid: sid.into(),
            generation: state.persistent.run_generation,
            state_identity,
            agent_identity,
        })
    }
}
pub fn evict_reaped_agent_off_loop(
    pools: &GatewayPools,
    slot: RunningSlot,
    store: impl SessionRepository + Send + 'static,
) -> Result<Task<Option<RunningSlot>>, ExecutorError> {
    pools.run_pool_io(GatewayPool::Housekeeping, move || {
        reaped_session_id(&store, &slot.sid)?;
        Some(slot)
    })
}
/// Compare and evict synchronously under the session owner's slot lock.
pub fn evict_if_reaped(
    reaped: Option<RunningSlot>,
    current: Option<&RunningSlot>,
    evict: impl FnOnce(&str, &str),
) -> bool {
    let Some(slot) = reaped else { return false };
    if current != Some(&slot) {
        return false;
    }
    evict(&slot.key, EVICTION_REASON);
    true
}

#[test]
fn eviction_requires_the_same_agent_and_generation() {
    let mut state = SessionState::default();
    assert!(RunningSlot::snapshot(&state, "key", "session", 1, 2).is_none());
    state.turn.agent = Some(serde_json::json!({}));
    let slot = RunningSlot::snapshot(&state, "key", "session", 1, 2).unwrap();
    let replaced = RunningSlot::snapshot(&state, "key", "session", 1, 3);
    assert!(!evict_if_reaped(
        Some(slot.clone()),
        replaced.as_ref(),
        |_, _| panic!()
    ));
    state.persistent.run_generation += 1;
    let later = RunningSlot::snapshot(&state, "key", "session", 1, 2);
    assert!(!evict_if_reaped(
        Some(slot.clone()),
        later.as_ref(),
        |_, _| panic!()
    ));
    assert!(evict_if_reaped(
        Some(slot.clone()),
        Some(&slot),
        |key, reason| assert_eq!((key, reason), ("key", "reaped_session_eviction"))
    ));
}
