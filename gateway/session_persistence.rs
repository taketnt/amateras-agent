//! Keep per-route and full snapshots ordered without holding the memory lock across database I/O.
use super::{
    session_contract::{AuthorityRefusal, SessionResult},
    session_routing_state::SessionStoreHost,
};
use crate::persistence::gateway::routing::RoutingRepository;
use serde_json::Value;
use std::{
    collections::{BTreeMap, HashMap},
    time::Instant,
};
type Routes = BTreeMap<String, Value>;
fn unavailable<E>(_: E) -> AuthorityRefusal {
    AuthorityRefusal::new("storage_unavailable")
}
pub fn snapshot_routing(host: &SessionStoreHost) -> SessionResult<(Routes, u64)> {
    let mut index = host.state.lock().map_err(unavailable)?;
    let mut data = index.unparsed_routes.clone();
    data.extend(index.entries.clone());
    Ok((data, index.next_full_snapshot_generation_locked()))
}
pub fn persist_routing_data(
    host: &SessionStoreHost,
    repo: &impl RoutingRepository,
    scope: &str,
    mut data: Routes,
    generation: u64,
    write_mirror: bool,
    mut mirror: impl FnMut(&Routes) -> SessionResult<()>,
) -> SessionResult<bool> {
    let _saved = host.save_lock.lock().map_err(unavailable)?;
    let mut applied = HashMap::new();
    let due = {
        let state = host.state.lock().map_err(unavailable)?;
        if generation <= state.persisted_routing_generation {
            return Ok(true);
        }
        for (k, (rev, raw)) in state
            .fast_persisted_entries
            .iter()
            .chain(&state.key_persistence_fences)
        {
            if *rev > applied.get(k).copied().unwrap_or(generation) {
                data.insert(k.clone(), serde_json::from_str(raw).map_err(unavailable)?);
                applied.insert(k.clone(), *rev);
            }
        }
        state.db_index_replace_allowed(generation)
    };
    let mut saved = false;
    if due {
        let entries = data
            .iter()
            .map(|(k, v)| (k.clone(), v.to_string()))
            .collect();
        if let Ok(retired) = repo.replace_routing_entries(&entries, scope) {
            saved = true;
            data.retain(|key, _| !retired.contains(key));
        }
    }
    let mut mirrored = false;
    loop {
        let late = {
            let mut state = host.state.lock().map_err(unavailable)?;
            let late: Vec<_> = state
                .key_persistence_fences
                .iter()
                .filter(|(k, (rev, _))| *rev > applied.get(*k).copied().unwrap_or(generation))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            if due && !saved {
                state.mark_db_sync(true, Instant::now())
            }
            if late.is_empty() && (mirrored || saved && !write_mirror) {
                if due {
                    state.mark_db_sync(!saved, Instant::now())
                }
                state.persisted_routing_generation = generation;
                state
                    .fast_persisted_entries
                    .retain(|_, (rev, _)| *rev > generation);
                return Ok(!due || saved);
            }
            late
        };
        for (key, (rev, raw)) in late {
            if saved {
                if repo.upsert_routing_entry(&key, &raw, scope).is_ok() {
                    host.state
                        .lock()
                        .map_err(unavailable)?
                        .fast_persisted_entries
                        .insert(key.clone(), (rev, raw.clone()));
                } else {
                    saved = false;
                    host.state
                        .lock()
                        .map_err(unavailable)?
                        .mark_db_sync(true, Instant::now());
                }
            }
            data.insert(
                key.clone(),
                serde_json::from_str(&raw).map_err(unavailable)?,
            );
            applied.insert(key, rev);
            mirrored = false;
        }
        if !mirrored && (write_mirror || !saved) {
            if let Err(e) = mirror(&data) {
                if !saved {
                    return Err(e);
                }
            }
            mirrored = true;
        }
    }
}
pub fn save_entry(
    host: &SessionStoreHost,
    repo: &impl RoutingRepository,
    scope: &str,
    key: &str,
    entry: &Value,
    revision: u64,
) -> SessionResult<bool> {
    let _save = host.save_lock.lock().map_err(unavailable)?;
    let mut raw = entry.to_string();
    let mut rev = revision;
    {
        let state = host.state.lock().map_err(unavailable)?;
        if state.key_revisions.get(key) != Some(&rev)
            || state.persisted_routing_generation >= rev
            || state
                .fast_persisted_entries
                .get(key)
                .is_some_and(|p| p.0 >= rev)
            || state
                .key_persistence_fences
                .get(key)
                .is_some_and(|p| p.0 > rev)
        {
            return Ok(false);
        }
    }
    loop {
        if let Err(e) = repo.upsert_routing_entry(key, &raw, scope) {
            host.state
                .lock()
                .map_err(unavailable)?
                .mark_db_sync(true, Instant::now());
            return Err(unavailable(e));
        }
        let mut state = host.state.lock().map_err(unavailable)?;
        state.fast_persisted_entries.insert(key.into(), (rev, raw));
        if let Some((next, value)) = state.key_persistence_fences.get(key).filter(|p| p.0 > rev) {
            rev = *next;
            raw = value.clone();
        } else {
            return Ok(rev == revision);
        }
    }
}
pub enum Change {
    Abort,
    Unchanged,
    Write(Value),
}
pub fn persist_entry_candidate(
    host: &SessionStoreHost,
    repo: &impl RoutingRepository,
    scope: &str,
    key: &str,
    prepare: impl Fn(&Value) -> Change,
) -> SessionResult<bool> {
    let _stripe = host.key_write_lock(key).lock().map_err(unavailable)?;
    let mut wrote = false;
    loop {
        let (observed, candidate, rev, reconcile) = {
            let mut state = host.state.lock().map_err(unavailable)?;
            let Some(current) = state.entries.get(key).cloned() else {
                return Ok(false);
            };
            let (candidate, reconcile) = match prepare(&current) {
                Change::Abort if wrote => (current.clone(), true),
                Change::Abort => return Ok(false),
                Change::Unchanged => return Ok(true),
                Change::Write(value) => (value, false),
            };
            (
                current,
                candidate,
                state.bump_key_revision_locked(key),
                reconcile,
            )
        };
        let saved = save_entry(host, repo, scope, key, &candidate, rev)?;
        if saved {
            wrote = !reconcile
        }
        let mut state = host.state.lock().map_err(unavailable)?;
        if state.entries.get(key) != Some(&observed) {
            return Ok(false);
        }
        if !saved
            || state.key_revisions.get(key) != Some(&rev)
            || state.last_full_snapshot_generation > rev
            || state.persisted_routing_generation > rev
        {
            continue;
        }
        if reconcile {
            return Ok(false);
        }
        state.entries.insert(key.into(), candidate);
        return Ok(true);
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        origin,
        session_id,
    }
    Entry {
        session_id,
    }
}

crate::native::inputs::required! {
    Data {
        origin,
    }
    EntryData {
        session_id,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Origin {
        platform,
    }
    Raw {
        session_id,
    }
}
