//! Resolve one profile against a verified, tenant-scoped gateway. No automatic control socket calls.
use super::{
    host_rendezvous::{record_names_live_owner, HostRecord, Observation, ROLE_GATEWAY},
    session_authorities::served_profile_name,
};
use serde_json::Value;
use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
pub const ATTACH_CHANNEL_WAIT_S: u64 = 5;
pub const CHANNEL_POLL_MS: u64 = 250;
pub const HOST_GATEWAY_CACHE_TTL_S: u64 = 2;
#[derive(Clone)]
pub struct HostGateway {
    pub pid: u32,
    pub home: PathBuf,
    pub profiles: Vec<String>,
    pub served_known: bool,
    pub standalone: bool,
}
pub fn profile_name_for_home(home: &Path) -> &str {
    served_profile_name(home)
}
fn root(home: &Path) -> &Path {
    home.parent()
        .filter(|p| p.file_name().is_some_and(|v| v == "profiles"))
        .and_then(Path::parent)
        .unwrap_or(home)
}
/// Supply canonical profile homes.
pub fn launched_by_other_tenant(owner: &Path, ours: &Path) -> bool {
    root(owner) != root(ours)
}
impl HostGateway {
    pub fn serves(&self, profile: &str) -> bool {
        let wanted = profile.trim().to_lowercase();
        self.served_known
            && !wanted.is_empty()
            && self
                .profiles
                .iter()
                .any(|s| s.trim().to_lowercase() == wanted)
    }
    pub fn describe(&self) -> String {
        let served = if !self.served_known {
            "unknown".into()
        } else if self.profiles.is_empty() {
            "none".into()
        } else {
            self.profiles.join(", ")
        };
        format!(
            "PID {} (profile {}, serves {})",
            self.pid,
            served_profile_name(&self.home),
            served
        )
    }
}
pub fn host_gateway(
    record: &HostRecord,
    obs: &Observation,
    identity: Option<&Value>,
) -> Option<HostGateway> {
    if record.role != ROLE_GATEWAY
        || !record.home.is_absolute()
        || !record_names_live_owner(record, obs)
    {
        return None;
    }
    let id = identity.filter(|id| {
        id["pid"].as_u64() == Some(u64::from(record.pid))
            && id.get("amateras_home").is_none_or(|h| {
                h.as_str()
                    .is_some_and(|s| Path::new(s) == record.home.as_path())
            })
    });
    let mut profiles = Vec::new();
    if let Some(info) = id {
        for v in info["served_profiles"].as_array().into_iter().flatten() {
            if let Some(name) = v.as_str() {
                profiles.push(name.to_owned());
            } else if let Some(home) = v["home"].as_str().or_else(|| v["profile_id"].as_str()) {
                if !launched_by_other_tenant(Path::new(home), &record.home) {
                    profiles.push(served_profile_name(Path::new(home)).into());
                }
            }
        }
        if profiles.is_empty() && info["served_profiles"].as_array().is_none_or(Vec::is_empty) {
            profiles.push(info["profile"].as_str().unwrap_or("default").into());
        }
    }
    Some(HostGateway {
        pid: record.pid,
        home: record.home.clone(),
        profiles,
        served_known: id.is_some(),
        standalone: id.is_some_and(|i| i["multiplex"] == false),
    })
}
#[derive(Default)]
pub struct ProbeCache(Option<(Instant, Option<HostGateway>)>);
impl ProbeCache {
    pub fn invalidate(&mut self) {
        self.0 = None;
    }
    pub fn probe(
        &mut self,
        wait: bool,
        read: impl FnOnce() -> Option<HostGateway>,
    ) -> Option<HostGateway> {
        if !wait {
            if let Some((at, result)) = &self.0 {
                if at.elapsed() < Duration::from_secs(HOST_GATEWAY_CACHE_TTL_S) {
                    return result.clone();
                }
            }
        }
        let result = read();
        self.0 = Some((Instant::now(), result.clone()));
        result
    }
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum HostAttachDecision {
    Start,
    Attach(u32),
    ReplaceHost(u32),
    WaitForChannel,
    RequestRescan,
    Refuse { transient: bool },
}
/// A start decision still requires an exclusive role lock. Unknown state is not proof of absence.
pub struct AttachOptions {
    pub standalone: bool,
    pub replace: bool,
    pub waited: bool,
    pub rescanned: bool,
}
pub fn decide(
    ours: &Path,
    self_pid: u32,
    owner: Option<&HostGateway>,
    peers: &[HostGateway],
    AttachOptions {
        standalone,
        replace,
        waited,
        rescanned,
    }: AttachOptions,
) -> HostAttachDecision {
    use HostAttachDecision::*;
    if !ours.is_absolute() {
        return Refuse { transient: false };
    }
    let profile = served_profile_name(ours);
    let relevant = |p: &HostGateway| p.pid != self_pid && !launched_by_other_tenant(&p.home, ours);
    let owner = owner.filter(|g| relevant(g));
    if let Some(g) = owner {
        if replace && (g.serves(profile) || !g.served_known) {
            return ReplaceHost(g.pid);
        }
        if !g.served_known && !waited {
            return WaitForChannel;
        }
    }
    if standalone {
        for peer in owner
            .into_iter()
            .chain(peers.iter())
            .filter(|g| relevant(g))
        {
            if !peer.served_known || peer.serves(profile) {
                return Refuse { transient: true };
            }
        }
        return Start;
    }
    let Some(g) = owner else { return Start };
    if g.serves(profile) {
        return Attach(g.pid);
    }
    if !rescanned {
        return RequestRescan;
    }
    if g.standalone && g.served_known {
        return Start;
    }
    Refuse {
        transient: !g.served_known,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    HostGateway {
        pid,
        home,
        profiles,
        served_known => true,
        standalone => false,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        home,
        profile_id,
    }
}

pub const CHANNEL_POLL_S: f64 = 0.25;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Answer {
        multiplex,
        served_profiles,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Entry {
        home_or_profile_id ["home", "profile_id"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Identity {
        multiplex,
        pid,
        profile || "default",
        served_profiles,
    }
}

crate::native::inputs::checks! {
    Answer {
        multiplex_is_false ["multiplex"] eq => false,
    }
    Identity {
        multiplex_is_false ["multiplex"] eq => false,
    }
}
