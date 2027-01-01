//! Profile sidebar snapshots. These reads do not attach a session or confer
//! the live generation authority used by subagent.tail, steer and interrupt.
use super::{contracts::registry::v1, method_ctx::Handler};
use crate::{
    agent::{
        redact::diagnostic,
        subagents::{child_run::preview_goal, registry::snapshot_started_at},
    },
    gateway::{
        session_contract::AuthorityRefusal,
        session_controls::{denied, fields, AuthorityConnection, ControlResult},
    },
    persistence::sqlite::gateway::routing::latest_route_id,
    terminal_backends::process_registry::{ProcessHost, ProcessRegistry},
    tools::process_registry_access::Caller,
};
use rusqlite::{Connection, OptionalExtension};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};

/// Stamped by the serving runtime. A profile may have the same name in
/// different stores, or a replacement runtime may serve a previous name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Scope {
    pub profile: String,
    pub subject: String,
    pub home: String,
    pub generation: u64,
    /// Only an unmultiplexed launch profile may also use legacy agent:main keys.
    pub sole: bool,
}
impl Scope {
    fn source<'a>(&self, route: &'a str) -> Option<&'a str> {
        if route.chars().any(char::is_control) {
            return None;
        }
        let mut parts = route.strip_prefix("agent:")?.split(':');
        let ns = parts.next()?;
        let own = crate::gateway::session::namespace(&self.profile)?;
        if ns != own && !(self.sole && ns == "main") {
            return None;
        }
        parts.next().filter(|s| !s.trim().is_empty())
    }
}

struct Child {
    owner: String,
    id: String,
    preview: String,
    status: String,
    started: Value,
}
#[derive(PartialEq, Eq)]
struct Parent {
    stored: String,
    route: String,
}
/// Capture only sidebar metadata under the live registry lease. No transcript,
/// process output, or handles are retained during storage or policy reads.
#[derive(Default)]
pub struct LiveWork {
    children: BTreeMap<(String, String), Child>,
    processes: BTreeMap<String, (u64, Parent)>,
}
fn label(v: &Value) -> Option<&str> {
    v.as_str()
        .filter(|s| !s.trim().is_empty() && !s.chars().any(char::is_control))
}
fn stale() -> AuthorityRefusal {
    AuthorityRefusal::new("stale_parent")
}
impl LiveWork {
    /// Use the stamped home, never a profile inferred from an agent id.
    pub fn child(&mut self, record: &Value) -> ControlResult<()> {
        if !record["depth"].is_null() && record["depth"] != 0 {
            return Ok(());
        }
        let (Some(home), Some(owner), Some(id), Some(status)) = (
            label(&record["owner_profile_home"]),
            label(&record["owner_agent_session_id"]),
            label(&record["subagent_id"]),
            label(&record["status"]),
        ) else {
            return Ok(());
        };
        let key = (home.to_owned(), id.to_owned());
        if self.children.contains_key(&key) {
            return Err(stale());
        }
        self.children.insert(
            key,
            Child {
                owner: owner.into(),
                id: id.into(),
                preview: record["goal_preview"].as_str().unwrap_or_default().into(),
                status: status.into(),
                started: snapshot_started_at(record),
            },
        );
        Ok(())
    }
    /// For a host with a distinct durable parent stamp, e.g. a restored
    /// process. This receives trusted registry metadata, never RPC parameters.
    pub fn process(
        &mut self,
        id: &str,
        generation: u64,
        stored: &str,
        route: &str,
    ) -> ControlResult<()> {
        if id.trim().is_empty() || generation == 0 {
            return Err(stale());
        }
        let parent = Parent {
            stored: stored.into(),
            route: route.into(),
        };
        match self.processes.entry(id.into()) {
            std::collections::btree_map::Entry::Vacant(slot) => {
                slot.insert((generation, parent));
            }
            std::collections::btree_map::Entry::Occupied(slot)
                if slot.get().0 != generation || slot.get().1 != parent =>
            {
                return Err(stale())
            }
            _ => {}
        }
        Ok(())
    }
    /// One call per authorized process caller. Multiple callers can see the
    /// same checkpoint. Do not poll or consume completion notifications.
    pub fn collect<H: ProcessHost>(
        &mut self,
        registry: &mut ProcessRegistry<H>,
        caller: &Caller,
    ) -> ControlResult<()> {
        for row in registry
            .visible_checkpoints(caller)
            .map_err(|_| denied())?
            .filter(|row| row.running())
        {
            let stored = if row.owner.task_id.is_empty() {
                &row.task_id
            } else {
                &row.owner.task_id
            };
            self.process(
                &row.key.id,
                row.key.generation,
                stored,
                &row.owner.session_key,
            )?;
        }
        Ok(())
    }
    fn relevant(&self, scope: &Scope) -> bool {
        self.children.keys().any(|(home, _)| home == &scope.home)
            || self
                .processes
                .values()
                .any(|(_, p)| !p.stored.is_empty() || scope.source(&p.route).is_some())
    }
}
pub trait RosterSource {
    /// The stamps must change if the principal, database, registry or access
    /// policy is replaced. Capture must release registry locks before returning.
    fn scope(&self) -> ControlResult<Scope>;
    fn capture(&mut self) -> ControlResult<LiveWork>;
    fn database(&self) -> ControlResult<Option<&Connection>>;
}
/// Adapter for a profile's existing job and process registries. Construct
/// under the host's profile lease with the same stamp as the borrowed store.
/// Callers are issued by the process host, never derived from a sidebar query.
pub struct Registries<'a, P: ProcessHost, D, F> {
    pub bound: &'a Scope,
    pub current: F,
    pub db: &'a Connection,
    pub jobs: &'a D,
    pub processes: &'a mut ProcessRegistry<P>,
    pub callers: &'a [Caller],
}
impl<
        P: ProcessHost,
        D: crate::gateway::session_ancillary::JobOwner,
        F: Fn() -> ControlResult<Scope>,
    > RosterSource for Registries<'_, P, D, F>
{
    fn scope(&self) -> ControlResult<Scope> {
        let live = (self.current)()?;
        if &live != self.bound {
            return Err(denied());
        }
        Ok(live)
    }
    fn capture(&mut self) -> ControlResult<LiveWork> {
        let mut work = LiveWork::default();
        for record in self.jobs.records() {
            if record["owner_profile_home"] == self.bound.home {
                work.child(record)?;
            }
        }
        for caller in self.callers {
            work.collect(self.processes, caller)?;
        }
        Ok(work)
    }
    fn database(&self) -> ControlResult<Option<&Connection>> {
        Ok(Some(self.db))
    }
}

pub struct WithRoster<'a, H, S> {
    pub host: &'a mut H,
    pub source: &'a mut S,
}
#[derive(Default)]
struct Counts {
    tasks: Vec<Value>,
    background: usize,
}
impl Counts {
    fn render(mut self, id: String) -> Value {
        self.tasks.sort_by(|a, b| {
            let time = |v: &Value| v["started_at"].as_f64().unwrap_or(f64::INFINITY);
            time(a)
                .total_cmp(&time(b))
                .then_with(|| a["subagent_id"].as_str().cmp(&b["subagent_id"].as_str()))
        });
        json!({"session_id":id,"subagents":self.tasks.len(),"background":self.background,"tasks":self.tasks})
    }
}
fn storage(_: rusqlite::Error) -> AuthorityRefusal {
    AuthorityRefusal::new("storage_unavailable")
}

/// A present durable id is authoritative even when it is absent from this
/// store. In particular never reassign an old job to a route's new chat.
struct Resolver<'a, H> {
    db: &'a Connection,
    scope: &'a Scope,
    host: &'a H,
    actor: &'a AuthorityConnection,
    ids: HashMap<String, bool>,
    routes: HashMap<String, Option<String>>,
}
impl<H: Handler> Resolver<'_, H> {
    fn visible(&mut self, id: &str) -> ControlResult<bool> {
        if id.trim().is_empty() || id.chars().any(char::is_control) {
            return Ok(false);
        }
        if let Some(v) = self.ids.get(id) {
            return Ok(*v);
        }
        let exists=self.db.prepare_cached("SELECT 1 FROM sessions WHERE id=?1 AND (profile_name IS NULL OR profile_name='' OR profile_name=?2)").map_err(storage)?
 .query_row([id,&self.scope.profile],|_|Ok(())).optional().map_err(storage)?.is_some();
        let allowed = exists && self.host.owns(self.actor, id);
        self.ids.insert(id.into(), allowed);
        Ok(allowed)
    }
    fn parent(&mut self, p: &Parent) -> ControlResult<Option<String>> {
        if !p.stored.is_empty() {
            return Ok(self.visible(&p.stored)?.then(|| p.stored.clone()));
        }
        let Some(source) = self.scope.source(&p.route) else {
            return Ok(None);
        };
        if let Some(id) = self.routes.get(&p.route) {
            return Ok(id.clone());
        }
        let mut id =
            latest_route_id(self.db, &self.scope.profile, source, &p.route).map_err(storage)?;
        if let Some(s) = &id {
            if !self.visible(s)? {
                id = None;
            }
        }
        self.routes.insert(p.route.clone(), id.clone());
        Ok(id)
    }
    fn resolve(&mut self, work: LiveWork) -> ControlResult<BTreeMap<String, Counts>> {
        let mut rows = BTreeMap::<String, Counts>::new();
        for ((home, _), child) in work.children {
            if home != self.scope.home || !self.visible(&child.owner)? {
                continue;
            }
            let goal = preview_goal(&diagnostic(&child.preview));
            rows.entry(child.owner).or_default().tasks.push(json!({"subagent_id":child.id,"goal":goal,"status":child.status,"started_at":child.started}));
        }
        for (_, parent) in work.processes.values() {
            if let Some(id) = self.parent(parent)? {
                rows.entry(id).or_default().background += 1;
            }
        }
        Ok(rows)
    }
}
impl<H: Handler, S: RosterSource> Handler for WithRoster<'_, H, S> {
    super::method_ctx::mounted!(host);
    fn work_roster(&mut self, a: &AuthorityConnection, p: &Value) -> ControlResult {
        a.authorize("session:read", p)?;
        fields(p, &["profile"])?;
        let scope = self.source.scope()?;
        if scope.profile != a.profile()
            || scope.subject != a.subject()
            || scope.home.trim().is_empty()
        {
            return Err(denied());
        }
        let work = self.source.capture()?;
        if self.source.scope()? != scope {
            return Err(denied());
        }
        if !work.relevant(&scope) {
            return Ok(json!({"sessions":[]}));
        }
        let Some(db) = self.source.database()? else {
            return Ok(json!({"sessions":[]}));
        };
        // Reuse a caller's existing snapshot without committing its transaction.
        let tx = if db.is_autocommit() {
            Some(db.unchecked_transaction().map_err(storage)?)
        } else {
            None
        };
        let rows = Resolver {
            db,
            scope: &scope,
            host: self.host,
            actor: a,
            ids: HashMap::new(),
            routes: HashMap::new(),
        }
        .resolve(work)?;
        if let Some(tx) = tx {
            tx.commit().map_err(storage)?;
        }
        let mut sessions = Vec::with_capacity(rows.len());
        for (id, row) in rows {
            self.host.owner(a, &id)?;
            sessions.push(row.render(id));
        }
        let value = json!({"sessions":sessions});
        v1("subagent.roster")
            .ok_or_else(stale)?
            .check_output(&value)
            .map_err(|_| stale())?;
        if self.source.scope()? != scope {
            return Err(denied());
        }
        Ok(value)
    }
}
