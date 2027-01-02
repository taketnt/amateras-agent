//! The runtime scope: which tenant, agent and actor the current activity serves.
//!
//! The scope and the profile state readers use (the `AMATERAS_HOME` override, the secret mapping,
//! the terminal policy) are one immutable [`ScopeState`] in one thread-local slot, the counterpart
//! of upstream's context variable. A bind is one change to that value; a reset removes its change
//! and replays the later ones, dropping any made inside a scope the result no longer has
//! ([`pop_state`]). Threads start with no state, as Python threads start with an empty context;
//! [`carry`] takes the caller's state along.
use std::{
    any::Any,
    cell::RefCell,
    collections::HashMap,
    fmt,
    sync::{Arc, LazyLock, Weak},
};

pub const LOCAL_TENANT: &str = "local";

/// A rejected scope value (upstream raises `ValueError` or `TypeError`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScopeError(pub String);

impl fmt::Display for ScopeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ScopeError {}

fn non_empty(value: &str, what: &str) -> Result<(), ScopeError> {
    if value.is_empty() {
        return Err(ScopeError(format!("{what} must be a non-empty string")));
    }
    Ok(())
}

/// A person: the member of a tenant an activity acts for.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Principal {
    pub id: String,
}

impl Principal {
    pub fn new(id: impl Into<String>) -> Result<Self, ScopeError> {
        let id = id.into();
        non_empty(&id, "Principal.id")?;
        Ok(Self { id })
    }
}

/// Work no person started (boot probes, config reloads): names why it runs.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct System {
    pub reason: String,
}

impl System {
    pub fn new(reason: impl Into<String>) -> Result<Self, ScopeError> {
        let reason = reason.into();
        non_empty(&reason, "System.reason")?;
        Ok(Self { reason })
    }
}

/// A set of a tenant's principals that owns shared agents.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Group {
    pub id: String,
}

impl Group {
    pub fn new(id: impl Into<String>) -> Result<Self, ScopeError> {
        let id = id.into();
        non_empty(&id, "Group.id")?;
        Ok(Self { id })
    }
}

/// `Principal | System`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Actor {
    Principal(Principal),
    System(System),
}

/// `Principal | Group`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Owner {
    Principal(Principal),
    Group(Group),
}

/// The single user of a local install.
pub static LOCAL_OWNER: LazyLock<Principal> = LazyLock::new(|| Principal { id: "owner".into() });

fn positive_int(value: i64, what: &str) -> Result<(), ScopeError> {
    if value < 1 {
        return Err(ScopeError(format!("{what} must be a positive int")));
    }
    Ok(())
}

/// The lease a turn runs under: the owner epoch and the session's runtime generation at the claim.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Fence {
    pub epoch: i64,
    pub generation: i64,
}

impl Fence {
    pub fn new(epoch: i64, generation: i64) -> Result<Self, ScopeError> {
        positive_int(epoch, "Fence.epoch")?;
        positive_int(generation, "Fence.generation")?;
        Ok(Self { epoch, generation })
    }
}

/// Who an activity serves: `(tenant, agent, actor)`, plus the agent's owner and whether the
/// activity may administer the agent. A turn's scope also carries its [`TurnScope`] part.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Scope {
    pub tenant: String,
    pub agent: String,
    pub actor: Actor,
    pub owner: Owner,
    pub can_administer: bool,
    pub turn: Option<TurnScope>,
}

/// What a turn adds to its [`Scope`]: the session, the turn id and the [`Fence`] it was claimed
/// under (upstream's `TurnScope` subclass).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct TurnScope {
    pub session: String,
    pub turn: String,
    pub fence: Fence,
}

impl Scope {
    /// A local scope may omit `owner` and `can_administer`: the owner is the local person (the
    /// actor when it is a person, else [`LOCAL_OWNER`]) and it may administer. A hosted scope
    /// must name both.
    pub fn new(
        tenant: impl Into<String>,
        agent: impl Into<String>,
        actor: Actor,
        owner: Option<Owner>,
        can_administer: Option<bool>,
    ) -> Result<Self, ScopeError> {
        let (tenant, agent) = (tenant.into(), agent.into());
        non_empty(&tenant, "Scope.tenant")?;
        non_empty(&agent, "Scope.agent")?;
        if (owner.is_none() || can_administer.is_none()) && tenant != LOCAL_TENANT {
            return Err(ScopeError(
                "a hosted Scope must name its owner and whether it may administer".into(),
            ));
        }
        let owner = owner.unwrap_or_else(|| match &actor {
            Actor::Principal(person) => Owner::Principal(person.clone()),
            Actor::System(_) => Owner::Principal(LOCAL_OWNER.clone()),
        });
        Ok(Self {
            tenant,
            agent,
            actor,
            owner,
            can_administer: can_administer.unwrap_or(true),
            turn: None,
        })
    }

    pub fn is_local(&self) -> bool {
        self.tenant == LOCAL_TENANT
    }

    /// The profile home this scope's state lives in: the agent path on a local install.
    pub fn home(&self) -> Option<&str> {
        self.is_local().then_some(self.agent.as_str())
    }

    /// This scope as one turn of *session*, run under *fence*.
    pub fn for_turn(
        &self,
        session: impl Into<String>,
        turn: impl Into<String>,
        fence: Fence,
    ) -> Result<Self, ScopeError> {
        let (session, turn) = (session.into(), turn.into());
        non_empty(&session, "TurnScope.session")?;
        non_empty(&turn, "TurnScope.turn")?;
        Ok(Self {
            turn: Some(TurnScope {
                session,
                turn,
                fence,
            }),
            ..self.clone()
        })
    }
}

/// A change that would split the bound scope, or move a hosted one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScopeSwitchRefused(pub String);

impl fmt::Display for ScopeSwitchRefused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ScopeSwitchRefused {}

/// An installed secret mapping plus the home it was built for, when the binder declared one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BoundSecrets {
    pub mapping: HashMap<String, String>,
    pub profile_home: Option<String>,
}

/// The terminal policy mapping or refusal; its owner module reads it back by type.
pub type Terminal = Arc<dyn Any + Send + Sync>;

/// Everything the current activity's profile state is read from, as one value.
#[derive(Clone, Default)]
pub struct ScopeState {
    pub scope: Option<Arc<Scope>>,
    pub home: Option<String>,
    pub secrets: Option<Arc<BoundSecrets>>,
    pub terminal: Option<Terminal>,
}

/// The fields one [`push_state`] sets (upstream's keyword arguments): `Some(value)` sets the
/// field to `value`, `None` leaves it.
#[derive(Clone, Default)]
pub struct StateFields {
    pub scope: Option<Option<Arc<Scope>>>,
    pub home: Option<Option<String>>,
    pub secrets: Option<Option<Arc<BoundSecrets>>>,
    pub terminal: Option<Option<Terminal>>,
}

impl StateFields {
    /// `{**self, **later}`.
    fn merged(&self, later: &Self) -> Self {
        Self {
            scope: later.scope.clone().or_else(|| self.scope.clone()),
            home: later.home.clone().or_else(|| self.home.clone()),
            secrets: later.secrets.clone().or_else(|| self.secrets.clone()),
            terminal: later.terminal.clone().or_else(|| self.terminal.clone()),
        }
    }
}

/// `dataclasses.replace(state, **fields)`.
fn replace(state: &ScopeState, fields: &StateFields) -> ScopeState {
    ScopeState {
        scope: fields.scope.clone().unwrap_or_else(|| state.scope.clone()),
        home: fields.home.clone().unwrap_or_else(|| state.home.clone()),
        secrets: fields
            .secrets
            .clone()
            .unwrap_or_else(|| state.secrets.clone()),
        terminal: fields
            .terminal
            .clone()
            .unwrap_or_else(|| state.terminal.clone()),
    }
}

/// `is` on two optional scopes.
fn same_scope(a: &Option<Arc<Scope>>, b: &Option<Arc<Scope>>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => Arc::ptr_eq(a, b),
        _ => false,
    }
}

/// One [`push_state`]: the fields it set, the scope it was made in (its owner), and a weak
/// reference to its token. A change whose token is gone can never be reset, so it is permanent.
struct Change {
    fields: StateFields,
    owner: Option<Arc<Scope>>,
    token: Weak<()>,
}

impl Change {
    fn resettable(&self) -> bool {
        self.token.strong_count() > 0
    }
}

struct Node {
    state: ScopeState,
    change: Arc<Change>,
    parent: Option<Arc<Node>>,
}

static EMPTY: LazyLock<ScopeState> = LazyLock::new(ScopeState::default);

thread_local! {
    static STATE: RefCell<Option<Arc<Node>>> = const { RefCell::new(None) };
}

fn get() -> Option<Arc<Node>> {
    STATE.with(|slot| slot.borrow().clone())
}

fn set(node: Option<Arc<Node>>) {
    STATE.with(|slot| *slot.borrow_mut() = node);
}

fn state_of(node: &Option<Arc<Node>>) -> ScopeState {
    node.as_ref()
        .map_or_else(|| EMPTY.clone(), |n| n.state.clone())
}

pub fn current_state() -> ScopeState {
    state_of(&get())
}

/// The bound scope, or `None` outside any scoped activity.
pub fn current_scope() -> Option<Arc<Scope>> {
    current_state().scope
}

/// Undoes one [`push_state`]. Resetting twice, or after the change was already removed (its
/// owning scope was reset), does nothing. Dropping it without a reset makes the change permanent.
pub struct StateToken {
    change: Arc<Change>,
    _alive: Arc<()>,
}

impl StateToken {
    pub fn reset(&self) -> Result<(), ScopeSwitchRefused> {
        pop_state(self)
    }
}

/// Merge every run of adjacent changes that can no longer be reset and share an owner into one
/// change, so a caller that discards its tokens keeps the chain as long as its live tokens.
/// Returns *node* itself when nothing folds.
fn fold(node: Option<Arc<Node>>) -> Option<Arc<Node>> {
    let mut chain = Vec::new();
    let mut cursor = node;
    while let Some(current) = cursor {
        cursor = current.parent.clone();
        chain.push(current);
    }
    let mut rebuilt: Option<Arc<Node>> = None;
    let mut folded = false;
    for current in chain.into_iter().rev() {
        let below = rebuilt.take();
        match below {
            Some(below)
                if !current.change.resettable()
                    && !below.change.resettable()
                    && same_scope(&current.change.owner, &below.change.owner) =>
            {
                let merged = Change {
                    fields: below.change.fields.merged(&current.change.fields),
                    owner: current.change.owner.clone(),
                    token: Weak::new(),
                };
                rebuilt = Some(Arc::new(Node {
                    state: current.state.clone(),
                    change: Arc::new(merged),
                    parent: below.parent.clone(),
                }));
                folded = true;
            }
            below => {
                rebuilt = Some(if folded {
                    Arc::new(Node {
                        state: current.state.clone(),
                        change: current.change.clone(),
                        parent: below,
                    })
                } else {
                    current
                });
            }
        }
    }
    rebuilt
}

/// Install the current state with *fields* changed.
pub fn push_state(fields: StateFields) -> StateToken {
    let node = fold(get());
    let state = state_of(&node);
    let alive = Arc::new(());
    let change = Arc::new(Change {
        owner: state.scope.clone(),
        token: Arc::downgrade(&alive),
        fields,
    });
    let next = replace(&state, &change.fields);
    set(Some(Arc::new(Node {
        state: next,
        change: change.clone(),
        parent: node,
    })));
    StateToken {
        change,
        _alive: alive,
    }
}

fn agent(scope: &Option<Arc<Scope>>) -> Option<(String, String)> {
    scope.as_ref().map(|s| (s.tenant.clone(), s.agent.clone()))
}

/// Python `repr` of a string, for the refusal message.
fn repr(text: &str) -> String {
    let quote = if text.contains('\'') && !text.contains('"') {
        '"'
    } else {
        '\''
    };
    let mut out = String::from(quote);
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c == quote => {
                out.push('\\');
                out.push(c)
            }
            c => out.push(c),
        }
    }
    out.push(quote);
    out
}

/// Remove *token*'s change from this thread's state. The changes made after it are replayed in
/// order, except those made inside a scope the replayed state no longer has. Leaving a hosted
/// agent is refused unless *token* is the bind that entered it.
pub fn pop_state(token: &StateToken) -> Result<(), ScopeSwitchRefused> {
    let mut node = get();
    let mut later = Vec::new();
    while let Some(current) = node.clone() {
        if Arc::ptr_eq(&current.change, &token.change) {
            break;
        }
        later.push(current.change.clone());
        node = current.parent.clone();
    }
    let Some(node) = node else {
        return Ok(());
    };
    let before = current_state();
    let mut rebuilt = node.parent.clone();
    for change in later.into_iter().rev() {
        let state = state_of(&rebuilt);
        if same_scope(&state.scope, &change.owner) {
            rebuilt = Some(Arc::new(Node {
                state: replace(&state, &change.fields),
                change,
                parent: rebuilt,
            }));
        }
    }
    let after = state_of(&rebuilt);
    if let Some(left) = before.scope.as_ref().filter(|s| !s.is_local()) {
        if agent(&after.scope) != agent(&before.scope) {
            let base = state_of(&node.parent);
            let entering = token.change.fields.scope.clone().flatten();
            let entered = agent(&entering) == agent(&before.scope)
                && agent(&before.scope) != agent(&base.scope);
            if !entered {
                return Err(ScopeSwitchRefused(format!(
                    "a reset would leave hosted agent {} (tenant {}) from inside it; only the bind that entered it can",
                    repr(&left.agent),
                    repr(&left.tenant)
                )));
            }
        }
    }
    set(rebuilt);
    Ok(())
}

/// Wrap *f* to run with the caller's state, on any thread and as often as called. Changes made
/// inside one run do not reach the caller or the next run.
pub fn carry<R>(mut f: impl FnMut() -> R + Send) -> impl FnMut() -> R + Send {
    let captured = get();
    move || {
        let previous = STATE.with(|slot| slot.replace(captured.clone()));
        struct Restore(Option<Option<Arc<Node>>>);
        impl Drop for Restore {
            fn drop(&mut self) {
                if let Some(previous) = self.0.take() {
                    set(previous);
                }
            }
        }
        let _restore = Restore(Some(previous));
        f()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn local(agent: &str) -> Arc<Scope> {
        let actor = Actor::Principal(LOCAL_OWNER.clone());
        Arc::new(Scope::new(LOCAL_TENANT, agent, actor, None, None).unwrap())
    }

    fn hosted(agent: &str) -> Arc<Scope> {
        let person = Principal::new("p").unwrap();
        let owner = Owner::Principal(person.clone());
        let scope = Scope::new(
            "t",
            agent,
            Actor::Principal(person),
            Some(owner),
            Some(false),
        );
        Arc::new(scope.unwrap())
    }

    fn home(value: &str) -> StateFields {
        StateFields {
            home: Some(Some(value.into())),
            ..Default::default()
        }
    }

    fn bind(scope: &Arc<Scope>) -> StateFields {
        StateFields {
            scope: Some(Some(scope.clone())),
            ..Default::default()
        }
    }

    #[test]
    fn scope_values_are_validated() {
        assert!(Principal::new("").is_err());
        assert!(System::new("").is_err());
        assert!(Group::new("").is_err());
        assert_eq!(
            Fence::new(0, 1).unwrap_err().0,
            "Fence.epoch must be a positive int"
        );
        let system = Actor::System(System::new("boot").unwrap());
        let scope = Scope::new(LOCAL_TENANT, "/h", system.clone(), None, None).unwrap();
        assert_eq!(scope.owner, Owner::Principal(LOCAL_OWNER.clone()));
        assert!(scope.can_administer && scope.home() == Some("/h"));
        assert!(Scope::new("t", "a", system, None, Some(true)).is_err());
        let turn = scope.for_turn("s", "1", Fence::new(1, 2).unwrap()).unwrap();
        assert_eq!(turn.turn.as_ref().unwrap().session, "s");
        assert!(scope.for_turn("", "1", Fence::new(1, 1).unwrap()).is_err());
        assert_eq!(hosted("a").home(), None);
    }

    #[test]
    fn out_of_order_resets_replay_later_changes() {
        let first = push_state(home("/a"));
        let second = push_state(home("/b"));
        first.reset().unwrap();
        assert_eq!(current_state().home.as_deref(), Some("/b"));
        second.reset().unwrap();
        second.reset().unwrap();
        assert!(current_state().home.is_none());
    }

    #[test]
    fn state_pushed_inside_a_scope_goes_with_it() {
        let outer = push_state(bind(&local("/p")));
        let inner = push_state(home("/p/home"));
        outer.reset().unwrap();
        let state = current_state();
        assert!(state.scope.is_none() && state.home.is_none());
        inner.reset().unwrap();
    }

    #[test]
    fn leaving_a_hosted_agent_needs_its_own_bind() {
        let enter = push_state(bind(&hosted("a")));
        let moved = push_state(bind(&hosted("b")));
        assert_eq!(
            enter.reset().unwrap_err().0,
            "a reset would leave hosted agent 'b' (tenant 't') from inside it; only the bind that entered it can"
        );
        assert_eq!(current_scope().unwrap().agent, "b");
        moved.reset().unwrap();
        enter.reset().unwrap();
        assert!(current_scope().is_none());
    }

    #[test]
    fn discarded_tokens_fold_and_stay() {
        for i in 0..100 {
            drop(push_state(home(&format!("/{i}"))));
        }
        let kept = push_state(home("/kept"));
        let mut depth = 0;
        let mut node = get();
        while let Some(current) = node {
            depth += 1;
            node = current.parent.clone();
        }
        assert_eq!(depth, 2);
        kept.reset().unwrap();
        assert_eq!(current_state().home.as_deref(), Some("/99"));
        set(None);
    }

    #[test]
    fn carry_takes_the_state_across_threads() {
        let token = push_state(home("/carried"));
        let mut run = carry(|| {
            let seen = current_state().home;
            drop(push_state(home("/inside")));
            seen
        });
        let seen = std::thread::spawn(move || (run(), run(), current_state().home))
            .join()
            .unwrap();
        assert_eq!(
            seen,
            (Some("/carried".into()), Some("/carried".into()), None)
        );
        assert_eq!(current_state().home.as_deref(), Some("/carried"));
        token.reset().unwrap();
    }
}
