//! Invalidate local credential bindings by scoped agent identity only.
//! The gateway never receives, decodes or forwards a provider credential.
use super::session_detached::running_key;
use crate::providers::ADOPTED_PROVIDERS;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};
pub fn authority_matches_home(profile: &str, owner_home: &Path) -> bool {
    let profile = profile.trim();
    if profile.is_empty() || !owner_home.is_absolute() {
        return false;
    }
    if profile.contains(['/', '\\']) {
        return Path::new(profile) == owner_home;
    }
    if owner_home
        .parent()
        .and_then(Path::file_name)
        .is_some_and(|s| s == "profiles")
    {
        owner_home.file_name().is_some_and(|s| s == profile)
    } else {
        profile == "default"
    }
}
pub struct AgentBinding {
    pub agent_id: u64,
    pub provider: String,
    pub owner_home: std::path::PathBuf,
}
pub fn refresh_single_agent_credentials(
    agent: &AgentBinding,
    provider: &str,
    home: &Path,
    invalidate: impl FnOnce(u64) -> bool,
) -> bool {
    let slug = provider.trim().to_ascii_lowercase();
    agent.owner_home == home
        && ADOPTED_PROVIDERS.contains(&slug.as_str())
        && agent.provider.trim().eq_ignore_ascii_case(&slug)
        && invalidate(agent.agent_id)
}
/// Call with a snapshot of the authority's own session routes and agent cache.
pub fn refresh_authority_provider_credentials(
    profile: &str,
    owner_home: &Path,
    provider: &str,
    sessions: &BTreeMap<String, String>,
    cache: &BTreeMap<String, AgentBinding>,
    mut invalidate: impl FnMut(u64) -> bool,
) -> usize {
    if !authority_matches_home(profile, owner_home) {
        return 0;
    }
    let running = cache.keys().cloned().collect();
    let mut keys = BTreeSet::new();
    for (sid, route) in sessions {
        keys.insert(sid.clone());
        if !route.is_empty() {
            keys.insert(route.clone());
            keys.insert(running_key(route, sid, &running));
        }
    }
    let mut seen = BTreeSet::new();
    keys.iter()
        .filter_map(|k| cache.get(k))
        .filter(|a| {
            a.owner_home == owner_home
                && seen.insert(a.agent_id)
                && refresh_single_agent_credentials(a, provider, owner_home, &mut invalidate)
        })
        .count()
}
