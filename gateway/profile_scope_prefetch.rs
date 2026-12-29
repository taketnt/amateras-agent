//! Profile-local preparation with invalidation fences. Hosts may call prepare on a worker.
use super::{run_profile_scope::prepare_profile_runtime_scope, session_identity::RoutingIdentity};
use crate::terminal_backends::terminal_scope::TerminalScope;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
pub struct Prepared<S> {
    handle: S,
    terminal: TerminalScope,
    generation: u64,
    epoch: u64,
}
impl<S> Prepared<S> {
    pub fn terminal(&self) -> &TerminalScope {
        &self.terminal
    }
}
struct State<S> {
    generation: u64,
    epochs: BTreeMap<PathBuf, u64>,
    ready: BTreeMap<PathBuf, Arc<Prepared<S>>>,
}
impl<S> State<S> {
    fn epoch(&self, home: &Path) -> u64 {
        self.epochs.get(home).copied().unwrap_or(0)
    }
    fn invalidate(&mut self, home: &Path) -> Result<(), String> {
        self.ready.remove(home);
        let epoch = self
            .epoch(home)
            .checked_add(1)
            .ok_or("profile epoch exhausted")?;
        self.epochs.insert(home.into(), epoch);
        Ok(())
    }
}
pub struct ProfileScopeCache<S> {
    state: Mutex<State<S>>,
}
impl<S> Default for ProfileScopeCache<S> {
    fn default() -> Self {
        Self {
            state: Mutex::new(State {
                generation: 0,
                epochs: BTreeMap::new(),
                ready: BTreeMap::new(),
            }),
        }
    }
}
impl<S> ProfileScopeCache<S> {
    fn lock(&self) -> Result<std::sync::MutexGuard<'_, State<S>>, String> {
        self.state.lock().map_err(|_| "scope unavailable".into())
    }
    pub fn clear_last_prepared(&self, home: &Path) -> Result<(), String> {
        self.lock()?.invalidate(home)
    }
    pub fn invalidate_all(&self) -> Result<(), String> {
        let mut state = self.lock()?;
        state.generation = state
            .generation
            .checked_add(1)
            .ok_or("scope generation exhausted")?;
        state.ready.clear();
        state.epochs.clear();
        Ok(())
    }
    pub fn authorization_scope_ready(&self, home: &Path) -> bool {
        self.lock()
            .is_ok_and(|state| state.ready.contains_key(home))
    }
    pub fn prepare_profile_scope(
        &self,
        home: &Path,
        fresh: bool,
        load: impl Fn(&Path) -> Result<S, String>,
        enter: impl Fn(&Path, &S) -> Result<TerminalScope, String>,
    ) -> Result<Arc<Prepared<S>>, String> {
        for _ in 0..2 {
            let (generation, epoch) = {
                let mut state = self.lock()?;
                if !fresh {
                    if let Some(scope) = state.ready.get(home) {
                        return Ok(Arc::clone(scope));
                    }
                }
                state.invalidate(home)?;
                (state.generation, state.epoch(home))
            };
            let (handle, terminal) = prepare_profile_runtime_scope(home, &load, &enter)?;
            let mut state = self.lock()?;
            if state.generation != generation {
                continue;
            }
            if state.epoch(home) != epoch {
                return Err("scope invalidated during preparation".into());
            }
            let prepared = Arc::new(Prepared {
                handle,
                terminal,
                generation,
                epoch,
            });
            state.ready.insert(home.into(), Arc::clone(&prepared));
            return Ok(prepared);
        }
        Err("scope generation changed".into())
    }
    /// A verdict computed while a refresh invalidated its snapshot is rejected.
    pub fn authorize_under(
        &self,
        home: &Path,
        check: impl FnOnce(&S, &TerminalScope) -> bool,
    ) -> bool {
        let Ok(Some(scope)) = self.lock().map(|state| state.ready.get(home).cloned()) else {
            return false;
        };
        check(&scope.handle, &scope.terminal)
            && self.lock().is_ok_and(|state| {
                state.generation == scope.generation
                    && state.epoch(home) == scope.epoch
                    && state
                        .ready
                        .get(home)
                        .is_some_and(|current| Arc::ptr_eq(current, &scope))
            })
    }
    pub fn prefetched_delivery_scopes(
        &self,
        id: &RoutingIdentity,
        launch: &Path,
        fresh: bool,
        load: impl Fn(&Path) -> Result<S, String>,
        enter: impl Fn(&Path, &S) -> Result<TerminalScope, String>,
    ) -> Result<Vec<Arc<Prepared<S>>>, String> {
        let mut seen = BTreeSet::new();
        [
            id.authorization_home.as_path(),
            id.runtime_home.as_path(),
            launch,
        ]
        .into_iter()
        .filter(|p| seen.insert(*p))
        .map(|p| self.prepare_profile_scope(p, fresh, &load, &enter))
        .collect()
    }
}
