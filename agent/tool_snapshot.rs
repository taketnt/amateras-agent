use super::{
    cache_bounds::publish_lru,
    frozen_value::{freeze, Frozen},
};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    path::PathBuf,
};
pub const MAX_PINNED: usize = 4096;
fn name(v: &Value) -> Option<&str> {
    v["function"]["name"].as_str().filter(|s| !s.is_empty())
}
pub fn agent_tool_names(defs: &[Value]) -> Vec<String> {
    defs.iter().filter_map(name).map(str::to_owned).collect()
}
pub fn tool_defs_content_changed(previous: &[Value], fresh: &[Value]) -> bool {
    previous != fresh
}
pub fn merge_preserving_prefix(
    current: &[Value],
    fresh: &[Value],
    registered: &HashSet<String>,
    held: &HashSet<String>,
) -> Vec<Value> {
    let mut available: HashMap<_, _> = fresh.iter().filter_map(|d| Some((name(d)?, d))).collect();
    let mut out = Vec::new();
    for d in current {
        let Some(n) = name(d) else { continue };
        if available.remove(n).is_some()
            || matches!(n, "tool_call" | "tool_search" | "tool_describe")
            || registered.contains(n)
        {
            out.push(d.clone())
        }
    }
    for d in fresh {
        if let Some(n) = name(d) {
            if let Some(last) = available.remove(n) {
                if !held.contains(n) {
                    out.push(last.clone())
                }
            }
        }
    }
    out
}
/// Caller supplies only registered and currently permitted definitions.
pub fn pinned_tool_defs(
    saved: &Value,
    fresh: &[Value],
    version: &str,
    keep_bytes: bool,
) -> Vec<Value> {
    let same = saved["version"].as_str() == Some(version);
    let items = saved.get("tools").unwrap_or(saved);
    let by_name: HashMap<_, _> = fresh.iter().filter_map(|d| Some((name(d)?, d))).collect();
    items
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| {
            let n = item.as_str().or_else(|| name(item))?;
            let current = *by_name.get(n)?;
            Some(if item.is_object() && (same || keep_bytes) {
                item.clone()
            } else {
                current.clone()
            })
        })
        .collect()
}
#[derive(Clone, Default)]
pub struct ToolSnapshot {
    tools: Vec<Value>,
    generation: u64,
}
impl ToolSnapshot {
    pub fn tools(&self) -> &[Value] {
        &self.tools
    }
    pub fn generation(&self) -> u64 {
        self.generation
    }
    pub fn pin(&self, version: &str) -> Value {
        json!({"version":version,"tools":self.tools})
    }
    /// Publish atomically. A failed pin leaves the prior generation intact.
    pub fn publish(
        &mut self,
        tools: Vec<Value>,
        persist: impl FnOnce(&Self) -> Result<(), String>,
    ) -> Result<bool, String> {
        let names = agent_tool_names(&tools);
        if names.len() != tools.len() || names.iter().collect::<HashSet<_>>().len() != names.len() {
            return Err("invalid or duplicate tool definition".into());
        }
        if !tool_defs_content_changed(&self.tools, &tools) {
            return Ok(false);
        }
        let next = Self {
            tools,
            generation: self
                .generation
                .checked_add(1)
                .ok_or("tool generation overflow")?,
        };
        persist(&next)?;
        *self = next;
        Ok(true)
    }
}
type PinRecord = ((PathBuf, String), (u64, Frozen));
#[derive(Default)]
pub struct PinnedSnapshots(VecDeque<PinRecord>);
impl PinnedSnapshots {
    pub fn record(&mut self, home: PathBuf, session: String, generation: u64, selection: &Value) {
        publish_lru(
            &mut self.0,
            (home, session),
            (generation, freeze(selection)),
            MAX_PINNED,
        );
    }
    pub fn matches(
        &self,
        home: &std::path::Path,
        session: &str,
        generation: u64,
        selection: &Value,
    ) -> bool {
        self.0
            .iter()
            .rev()
            .find(|((h, s), _)| h == home && s == session)
            .is_some_and(|(_, (g, sel))| *g == generation && *sel == freeze(selection))
    }
}

pub mod refresh {
    //! Publish a tool view built by the host. Snapshots cannot grant permission or invoke tools.
    use serde_json::{json, Value};
    use std::{
        collections::{BTreeMap, BTreeSet, VecDeque},
        path::{Path, PathBuf},
        sync::Arc,
    };

    type Names = BTreeSet<String>;
    type Definitions = BTreeMap<String, Value>;
    const BRIDGE: [&str; 3] = ["tool_search", "tool_describe", "tool_call"];
    pub fn tool_pin_version() -> &'static str {
        option_env!("AMATERAS_BUILD_SHA")
            .filter(|s| !s.is_empty())
            .unwrap_or(env!("CARGO_PKG_VERSION"))
    }
    fn name(v: &Value) -> &str {
        v["function"]["name"].as_str().unwrap_or("")
    }
    use super::agent_tool_names;
    fn indexed(defs: &[Value]) -> Result<Definitions, &'static str> {
        let mut out = Definitions::new();
        for d in defs {
            let n = name(d);
            if n.trim().is_empty() || n.chars().any(char::is_control) {
                return Err("invalid tool name");
            }
            if out.insert(n.into(), d.clone()).is_some() {
                return Err("duplicate tool identity");
            }
        }
        Ok(out)
    }
    fn bridge(n: &str) -> bool {
        BRIDGE.contains(&n)
    }
    #[derive(Clone, Default, PartialEq)]
    pub struct Snapshot {
        pub tools: Vec<Value>,
        pub generation: Option<u64>,
        pub selection: Value,
        pub engine_names: Names,
        pub memory_names: Names,
        pub delegation_backend: Option<String>,
    }
    impl Snapshot {
        pub fn valid_tool_names(&self) -> Names {
            agent_tool_names(&self.tools).into_iter().collect()
        }
        pub fn pin(&self) -> Value {
            let mut v = json!({"version":tool_pin_version(),"tools":self.tools,"memory_provider_tool_names":self.memory_names});
            if let Some(b) = self.delegation_backend.as_deref().filter(|s| !s.is_empty()) {
                v["delegation_backend"] = json!(b);
            }
            v
        }
    }
    /// Registry and policy decisions are supplied atomically by the owner of this session.
    #[derive(Default)]
    pub struct ToolView {
        pub registered: Definitions,
        pub permitted: Names,
        pub dropped: Names,
        pub live_memory: Names,
        pub allowed_backends: Names,
        pub dynamic: Vec<Value>,
    }
    impl ToolView {
        fn permits(&self, n: &str) -> bool {
            self.permitted.contains(n) && !self.dropped.contains(n)
        }
        fn finish(&self, defs: &mut Vec<Value>) -> Result<(), &'static str> {
            defs.retain(|v| self.permits(name(v)));
            let mut names: Names = indexed(defs)?.into_keys().collect();
            for d in &self.dynamic {
                if self.permits(name(d)) && names.insert(name(d).into()) {
                    defs.push(d.clone());
                }
            }
            indexed(defs)?;
            Ok(())
        }
    }
    #[derive(Default)]
    pub struct ToolSnapshot {
        live: Snapshot,
        owner: Arc<()>,
    }
    pub struct Undo {
        owner: Arc<()>,
        before: Snapshot,
    }
    pub struct Publication {
        pub added: Names,
        pub repin: bool,
        pub undo: Undo,
    }
    impl ToolSnapshot {
        pub fn current(&self) -> &Snapshot {
            &self.live
        }
        pub fn undo_tool_refresh(&mut self, undo: Undo) -> bool {
            if !Arc::ptr_eq(&self.owner, &undo.owner) {
                return false;
            }
            self.live = undo.before;
            self.owner = Arc::new(());
            true
        }
        fn publish(&mut self, next: Snapshot) -> Publication {
            let before = std::mem::replace(&mut self.live, next);
            let added = self
                .live
                .valid_tool_names()
                .difference(&before.valid_tool_names())
                .cloned()
                .collect();
            let repin = self.live.tools != before.tools
                || self.live.memory_names != before.memory_names
                || self.live.engine_names != before.engine_names
                || self.live.delegation_backend != before.delegation_backend;
            self.owner = Arc::new(());
            Publication {
                added,
                repin,
                undo: Undo {
                    owner: self.owner.clone(),
                    before,
                },
            }
        }
        /// None means a newer snapshot already won. No discovery or tool call runs here.
        pub fn refresh_agent_mcp_tools(
            &mut self,
            mut next: Snapshot,
            built_generation: u64,
            view: &ToolView,
            preserve_prefix: bool,
            content_aware: bool,
        ) -> Result<Option<Publication>, &'static str> {
            let generation = next.generation.ok_or("missing registry generation")?;
            if generation > built_generation {
                return Err("inconsistent registry generation");
            }
            if self
                .live
                .generation
                .is_some_and(|current| generation < current)
            {
                return Ok(None);
            }
            let old = self.live.valid_tool_names();
            view.finish(&mut next.tools)?;
            if preserve_prefix {
                let frozen = Some(built_generation) == self.live.generation
                    && self.live.selection == next.selection;
                let fresh = indexed(&next.tools)?;
                let mut merged: Vec<Value> = self
                    .live
                    .tools
                    .iter()
                    .filter(|v| {
                        let n = name(v);
                        view.permits(n)
                            && (fresh.contains_key(n)
                                || view.registered.contains_key(n)
                                || bridge(n))
                    })
                    .cloned()
                    .collect();
                merged.extend(next.tools.into_iter().filter(|v| {
                    let n = name(v);
                    !old.contains(n) && !(frozen && (view.registered.contains_key(n) || bridge(n)))
                }));
                next.tools = merged;
                next.delegation_backend = self.live.delegation_backend.clone();
                for (new, prior) in [
                    (&mut next.memory_names, &self.live.memory_names),
                    (&mut next.engine_names, &self.live.engine_names),
                ] {
                    new.retain(|n| !old.contains(n));
                    new.extend(prior.intersection(&old).cloned());
                }
            }
            let visible = next.valid_tool_names();
            next.engine_names.retain(|n| visible.contains(n));
            next.memory_names
                .retain(|n| visible.contains(n) && view.live_memory.contains(n));
            if !next.engine_names.is_disjoint(&next.memory_names) {
                return Err("conflicting tool owners");
            }
            if preserve_prefix
                && !content_aware
                && old == visible
                && self.live.engine_names == next.engine_names
                && self.live.memory_names == next.memory_names
            {
                next.tools = self.live.tools.clone();
            }
            if next
                .delegation_backend
                .as_ref()
                .is_some_and(|b| !view.allowed_backends.contains(b))
            {
                return Err("unavailable delegation backend");
            }
            Ok(Some(self.publish(next)))
        }
        pub fn restore_agent_tool_prefix(
            &mut self,
            saved: &Value,
            view: &ToolView,
            held: PinMatch,
        ) -> Result<Option<Publication>, &'static str> {
            let Some(items) = saved
                .get("tools")
                .unwrap_or(saved)
                .as_array()
                .filter(|a| !a.is_empty())
            else {
                return Ok(None);
            };
            let same = saved["version"] == tool_pin_version();
            let fresh = indexed(&self.live.tools)?;
            let memory = saved["memory_provider_tool_names"]
                .as_array()
                .map(|a| a.iter().filter_map(Value::as_str).collect::<BTreeSet<_>>());
            let mut merged = Vec::new();
            let mut seen = Names::new();
            let mut claimed = Names::new();
            for item in items {
                let n = item.as_str().unwrap_or_else(|| name(item));
                if n.is_empty() || !view.permits(n) {
                    continue;
                }
                let replacement = fresh.get(n).or_else(|| view.registered.get(n));
                let was_memory = memory.as_ref().map_or_else(
                    || self.live.memory_names.contains(n) && !view.registered.contains_key(n),
                    |set| set.contains(n),
                );
                let is_memory = self.live.memory_names.contains(n) && view.live_memory.contains(n);
                let keep = same
                    && item.is_object()
                    && was_memory == is_memory
                    && (replacement.is_some()
                        || (held != PinMatch::Absent && bridge(n))
                        || is_memory);
                let Some(def) = (if keep { Some(item) } else { replacement }) else {
                    continue;
                };
                if name(def) != n || !seen.insert(n.into()) {
                    return Err("conflicting pinned tool identity");
                }
                if is_memory {
                    claimed.insert(n.into());
                }
                merged.push(def.clone());
            }
            for def in &self.live.tools {
                let n = name(def);
                if seen.contains(n)
                    || (held == PinMatch::Frozen && (view.registered.contains_key(n) || bridge(n)))
                {
                    continue;
                }
                merged.push(def.clone());
                if self.live.memory_names.contains(n) && view.live_memory.contains(n) {
                    claimed.insert(n.into());
                }
            }
            view.finish(&mut merged)?;
            let mut next = self.live.clone();
            next.tools = merged;
            let members = next.valid_tool_names();
            next.engine_names.retain(|n| members.contains(n));
            next.memory_names = claimed.intersection(&members).cloned().collect();
            if let Some(backend) = saved["delegation_backend"]
                .as_str()
                .filter(|b| view.allowed_backends.contains(*b))
            {
                next.delegation_backend = Some(backend.to_owned());
            }
            let mut result = self.publish(next);
            result.repin |= !same || self.live.tools != *items;
            Ok(Some(result))
        }
    }
    pub fn pinned_tool_defs(saved: &Value, registered: &Definitions) -> Vec<Value> {
        saved
            .get("tools")
            .unwrap_or(saved)
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|d| {
                if let Some(n) = d.as_str() {
                    registered.get(n).cloned()
                } else if !name(d).is_empty() {
                    Some(d.clone())
                } else {
                    None
                }
            })
            .collect()
    }
    #[derive(PartialEq, Eq, Clone, Copy)]
    pub enum PinMatch {
        Absent,
        Changed,
        Frozen,
    }
    #[derive(Default)]
    pub struct PinnedSnapshots {
        entries: VecDeque<(PathBuf, String, u64, Value)>,
    }
    impl PinnedSnapshots {
        pub fn status(&self, home: &Path, sid: &str, snapshot: &Snapshot) -> PinMatch {
            match self
                .entries
                .iter()
                .find(|(h, id, _, _)| h == home && id == sid)
            {
                None => PinMatch::Absent,
                Some((_, _, g, sel))
                    if Some(*g) == snapshot.generation && sel == &snapshot.selection =>
                {
                    PinMatch::Frozen
                }
                Some(_) => PinMatch::Changed,
            }
        }
        /// Caller supplies a profile-bound store. Cache entries appear only after successful persistence.
        pub fn persist_agent_tool_names(
            &mut self,
            home: &Path,
            sid: &str,
            snapshot: &Snapshot,
            persist: impl FnOnce(&str, &Value) -> Result<(), String>,
        ) -> Result<(), String> {
            if sid.trim().is_empty() {
                return Err("missing session id".into());
            }
            persist(sid, &snapshot.pin())?;
            self.entries.retain(|(h, id, _, _)| h != home || id != sid);
            if let Some(g) = snapshot.generation {
                if self.entries.len() >= 4096 {
                    self.entries.pop_front();
                }
                self.entries.push_back((
                    home.to_path_buf(),
                    sid.into(),
                    g,
                    snapshot.selection.clone(),
                ));
            }
            Ok(())
        }
    }
}

pub const PINNED_SNAPSHOTS_MAX: usize = 4096;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Schema {
        name => "",
    }
}

crate::native::inputs::required! {
    Before {
        engine_names,
        memory_names,
    }
    Norm {
        name,
    }
    Schema {
        name,
    }
    Undo {
        after,
        before,
        owner,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Enabled {
        context_engine ["context_engine"],
    }
    NameSet {
        memory ["memory"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Identity {
        sha_or_version ["sha", "version"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    After {
        delegation_backend ["_delegation_backend"],
        memory_names,
        tools,
    }
    Before {
        delegation_backend ["_delegation_backend"],
        memory_names,
        tools,
    }
    Identity {
        sha,
        version,
    }
    Live {
        tools,
    }
    Saved {
        delegation_backend,
        memory_provider_tool_names,
        tools || [],
        version,
    }
    ToolDef {
        function || {},
    }
}

crate::native::inputs::assign! {
    Pin {
        set_delegation_backend ["delegation_backend"],
        set_memory_provider_tool_names ["memory_provider_tool_names"],
    }
    State {
        set_engine_names ["engine_names"],
        set_memory_names ["memory_names"],
    }
}

crate::native::inputs::checks! {
    Identity {
        has_version ["version"] truthy,
    }
}
