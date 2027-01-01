//! Per-owner registry. All mutating controls require an exact generation and host authorization.
use std::collections::{BTreeMap, VecDeque};
pub const MAX_ANCESTOR_HOPS: usize = 8;
pub const RECENT_SUBAGENTS_CAP: usize = 200;
pub type Check<T> = Result<T, &'static str>;
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct Key {
    pub owner: String,
    pub id: String,
    pub generation: u64,
}
impl Key {
    pub fn valid(&self) -> bool {
        self.generation > 0
            && [&self.owner, &self.id]
                .iter()
                .all(|s| !s.trim().is_empty() && !s.chars().any(char::is_control))
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Queued,
    Running,
    Stopping,
    Cancelled,
    Completed,
    Failed,
    Resumable,
}
impl State {
    pub fn active(self) -> bool {
        matches!(self, Self::Queued | Self::Running | Self::Stopping)
    }
}
#[derive(Clone, Debug)]
pub struct Record {
    pub key: Key,
    pub session: String,
    pub state: State,
    pub task_index: usize,
    pub started_at: Option<u64>,
}
pub enum Action<'a> {
    Queue,
    Start(&'a super::spawn::SpawnPlan),
    Stop,
    Steer(&'a str),
    Resume { message: &'a str, session: &'a str },
    ResumeCandidate,
    Reattach(&'a std::path::Path),
    ClaimDelivery,
    CompleteDelivery,
}
/// Authenticate the caller and match the operation and generation against the live owner.
pub trait Approval {
    fn approve(&mut self, key: &Key, action: Action<'_>) -> Check<()>;
}
#[derive(Default)]
pub struct Registry {
    rows: BTreeMap<(String, String), Record>,
    generations: BTreeMap<(String, String), u64>,
    recent: VecDeque<Key>,
    paused: bool,
}
fn index(k: &Key) -> (String, String) {
    (k.owner.clone(), k.id.clone())
}
impl Registry {
    pub fn set_spawn_paused(&mut self, paused: bool) {
        self.paused = paused
    }
    pub fn is_spawn_paused(&self) -> bool {
        self.paused
    }
    pub fn lookup(&self, key: &Key) -> Check<&Record> {
        self.rows
            .get(&index(key))
            .filter(|r| r.key == *key)
            .ok_or("unknown or stale subagent")
    }
    pub fn active<'a>(&'a self, owner: &'a str) -> impl Iterator<Item = &'a Record> {
        self.rows
            .values()
            .filter(move |r| r.key.owner == owner && r.state.active())
    }
    pub fn queue(
        &mut self,
        key: Key,
        session: String,
        task_index: usize,
        gate: &mut impl Approval,
    ) -> Check<()> {
        if self.paused || !key.valid() || session.trim().is_empty() {
            return Err("invalid or paused delegation");
        }
        let idx = index(&key);
        if self
            .generations
            .get(&idx)
            .is_some_and(|&g| g >= key.generation)
            || self
                .rows
                .get(&idx)
                .is_some_and(|r| r.state.active() || r.state == State::Resumable)
        {
            return Err("duplicate delegation");
        }
        gate.approve(&key, Action::Queue)?;
        self.generations.insert(idx.clone(), key.generation);
        self.rows.insert(
            idx,
            Record {
                key,
                session,
                state: State::Queued,
                task_index,
                started_at: None,
            },
        );
        Ok(())
    }
    pub(super) fn resume(
        &mut self,
        prior: &Key,
        session: &str,
        message: &str,
        gate: &mut impl Approval,
    ) -> Check<Key> {
        if self.paused
            || self.lookup(prior)?.state != State::Resumable
            || message.trim().is_empty()
            || session.is_empty()
        {
            return Err("not resumable");
        }
        let mut next = prior.clone();
        next.generation = next
            .generation
            .checked_add(1)
            .ok_or("generation exhausted")?;
        gate.approve(&next, Action::Resume { message, session })?;
        let row = self.rows.get_mut(&index(prior)).ok_or("missing record")?;
        row.key = next.clone();
        row.state = State::Queued;
        row.started_at = None;
        row.session = session.to_owned();
        self.generations.insert(index(prior), next.generation);
        Ok(next)
    }
    pub(super) fn claim_start(&mut self, key: &Key, now: u64) -> Check<()> {
        if self.paused || self.lookup(key)?.state != State::Queued {
            return Err("not queued");
        }
        let row = self.rows.get_mut(&index(key)).ok_or("missing record")?;
        row.started_at = Some(now);
        row.state = State::Running;
        Ok(())
    }
    pub fn steer(&self, key: &Key, message: &str, gate: &mut impl Approval) -> Check<()> {
        if self.lookup(key)?.state != State::Running || message.trim().is_empty() {
            return Err("not steerable");
        }
        gate.approve(key, Action::Steer(message))
    }
    pub fn interrupt(&mut self, key: &Key, gate: &mut impl Approval) -> Check<State> {
        let state = self.lookup(key)?.state;
        if !state.active() {
            return Err("already stopped");
        }
        gate.approve(key, Action::Stop)?;
        if state == State::Queued {
            self.settle(key, State::Cancelled)?;
            return Ok(State::Cancelled);
        }
        self.rows
            .get_mut(&index(key))
            .ok_or("missing record")?
            .state = State::Stopping;
        Ok(State::Stopping)
    }
    pub fn settle(&mut self, key: &Key, state: State) -> Check<()> {
        let old = self.lookup(key)?.state;
        if !old.active()
            || state.active()
            || (old == State::Queued && !matches!(state, State::Failed | State::Cancelled))
        {
            return Err("invalid terminal transition");
        }
        self.rows
            .get_mut(&index(key))
            .ok_or("missing record")?
            .state = if old == State::Stopping {
            State::Cancelled
        } else {
            state
        };
        self.recent.push_back(key.clone());
        while self.recent.len() > RECENT_SUBAGENTS_CAP {
            if let Some(k) = self.recent.pop_front() {
                if self.lookup(&k).is_ok_and(|r| !r.state.active()) {
                    self.rows.remove(&index(&k));
                }
            }
        }
        Ok(())
    }
}
pub fn ancestor_session_ids(start: &str, parents: &BTreeMap<String, String>) -> Vec<String> {
    let mut ids = Vec::new();
    let mut current = start.to_string();
    for _ in 0..MAX_ANCESTOR_HOPS {
        let Some(parent) = parents.get(&current) else {
            break;
        };
        if parent.is_empty() || parent == start || ids.contains(parent) {
            break;
        }
        current = parent.clone();
        ids.push(current.clone());
    }
    ids
}

crate::native::failure::named! {
    StoppedBeforeStart: ["Exception"],
}

pub const ORDERED_PRIVATE_RECORD_KEYS: &[&str] = &[
    "agent",
    "owner_session_id",
    "owner_transport",
    "owner_session_record",
    "accepting_steer",
    "goal_preview",
    "owner_profile_home",
    "start_claimed",
];

crate::native::inputs::fields! {
    @module result_inputs;
    Record {
        accepting_steer => false,
        agent,
        ancestor_owner_session_ids,
        delegation_id,
        goal,
        model,
        owner_agent_session_id || "",
        owner_session_id,
        owner_session_record,
        owner_transport,
        start_claimed,
        started_at,
        status,
        subagent_id,
    }
}

crate::native::inputs::required! {
    Prev {
        owner_agent_session_id,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Build {
        route ["route"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Owner {
        transport,
    }
    Prev {
        owner_agent_session_id,
    }
}

crate::native::inputs::edits! {
    Record {
        setdefault_accepting_steer insert ["accepting_steer"] => true,
    }
}

crate::native::inputs::assign! {
    Payload {
        set_note ["note"],
    }
    Record {
        set_accepting_steer ["accepting_steer"] => false,
        set_start_claimed ["start_claimed"] => true,
    }
    Retained {
        set_ancestor_owner_session_ids ["ancestor_owner_session_ids"],
        set_state ["state"],
    }
}

crate::native::inputs::checks! {
    Prev {
        has_owner_agent_session_id ["owner_agent_session_id"] truthy,
    }
    Record {
        owner_transport_is_null ["owner_transport"] eq => null,
        status_is_queued ["status"] eq => "queued",
        status_is_running ["status"] eq => "running",
    }
}

/// Registration time is not the start of execution.
pub fn snapshot_started_at(record: &serde_json::Value) -> serde_json::Value {
    if record["status"] == "queued" || !record["started_at"].is_number() {
        serde_json::Value::Null
    } else {
        record["started_at"].clone()
    }
}

/// Identity of one live agent allocation. The owner must never recycle this
/// token while a job dispatch may still reference it, including across reloads.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Instance(pub u64);

/// Owner-only spawn metadata. A missing parent models an expired weak link.
/// Session ids can survive a rebuild, instance identities cannot.
#[derive(Clone, Debug)]
pub struct SpawnNode {
    pub instance: Instance,
    pub parent: Option<Instance>,
    pub store: String,
    pub session: String,
    pub fallback_route: Option<String>,
}

/// Captured together with the active rows under the registry lease. Bindings
/// refer to the active generation in this snapshot, never to client input.
#[derive(Default)]
pub struct SpawnTree {
    nodes: BTreeMap<Instance, SpawnNode>,
    bindings: BTreeMap<String, (u64, Instance)>,
    bound: std::collections::BTreeSet<Instance>,
    resident: Option<Instance>,
}
impl SpawnTree {
    pub fn new(
        resident: Option<Instance>,
        nodes: impl IntoIterator<Item = SpawnNode>,
    ) -> Check<Self> {
        let mut tree = Self::default();
        for node in nodes {
            let id = node.instance;
            if id.0 == 0
                || node.store.trim().is_empty()
                || node.parent == Some(id)
                || node.parent == Some(Instance(0))
                || tree.nodes.insert(id, node).is_some()
            {
                return Err("invalid spawn tree");
            }
        }
        if let Some(id) = resident {
            let parent = tree.nodes.get(&id).ok_or("missing resident")?;
            if parent.session.trim().is_empty() || parent.fallback_route.is_some() {
                return Err("invalid resident");
            }
        }
        tree.resident = resident;
        Ok(tree)
    }
    pub fn bind(&mut self, id: &str, generation: u64, instance: Instance) -> Check<()> {
        if id.trim().is_empty()
            || generation == 0
            || self.resident == Some(instance)
            || !self.nodes.contains_key(&instance)
            || self.bindings.contains_key(id)
            || !self.bound.insert(instance)
        {
            return Err("invalid spawn binding");
        }
        self.bindings.insert(id.into(), (generation, instance));
        Ok(())
    }
    pub fn resident(&self) -> Option<&SpawnNode> {
        self.nodes.get(&self.resident?)
    }
    pub fn child(&self, id: &str, generation: u64, store: &str) -> Option<Instance> {
        let &(current, instance) = self.bindings.get(id)?;
        (current == generation && self.nodes.get(&instance)?.store == store).then_some(instance)
    }
    /// Walk nearest first, stopping before a broken link, a different store,
    /// a cycle or the registry depth limit. Never infer edges from session ids.
    pub fn ancestors(&self, start: Instance) -> impl Iterator<Item = &SpawnNode> {
        let mut current = self.nodes.get(&start);
        let mut seen = [start; MAX_ANCESTOR_HOPS + 1];
        let mut count = 1;
        std::iter::from_fn(move || {
            let child = current.take()?;
            let parent = self.nodes.get(&child.parent?)?;
            if count > MAX_ANCESTOR_HOPS
                || seen[..count].contains(&parent.instance)
                || child.store != parent.store
            {
                return None;
            }
            seen[count] = parent.instance;
            count += 1;
            current = Some(parent);
            Some(parent)
        })
    }
}
