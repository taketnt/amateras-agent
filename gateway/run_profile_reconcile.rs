//! Reconcile an explicit supervisor snapshot. A failed inventory never means removal.
use super::{
    run_platform_reconcile::PlatformChangeLedger,
    session_authorities::{served_profile_name, SessionAuthorities},
};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{self, Read},
    path::{Path, PathBuf},
};
pub const PROFILE_RESCAN_INTERVAL_SECS: u64 = 30;
pub const OWN_GATEWAY_PROBE_TIMEOUT_SECS: u64 = 5;
pub const RETIRE_WAIT_SECS: u64 = 10;
#[derive(Clone, PartialEq, Eq)]
pub struct ProfileSignature {
    config: Option<[u8; 32]>,
    env: Option<[u8; 32]>,
}
fn stat_signature(path: &Path) -> io::Result<Option<[u8; 32]>> {
    let meta = match path.symlink_metadata() {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        other => other?,
    };
    if !meta.is_file() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut file = std::fs::File::open(path)?;
    let mut hash = Sha256::new();
    let mut bytes = [0u8; 8192];
    loop {
        let n = file.read(&mut bytes)?;
        if n == 0 {
            break;
        }
        hash.update(&bytes[..n]);
    }
    Ok(Some(hash.finalize().into()))
}
pub fn profile_serve_signature(
    home: &Path,
    backend_version: Option<&[u8]>,
) -> io::Result<ProfileSignature> {
    let config = match backend_version {
        Some(version) => Some(Sha256::digest(version).into()),
        None => stat_signature(&home.join("config.yaml"))?,
    };
    Ok(ProfileSignature {
        config,
        env: stat_signature(&home.join(".env"))?,
    })
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum OwnerProbe {
    Available,
    RunningElsewhere,
    Unknown,
}
pub struct Candidate {
    pub home: PathBuf,
    pub probe: OwnerProbe,
    pub parked: bool,
    pub signature: Option<ProfileSignature>,
}
#[derive(Default)]
pub struct ReconcileReceipt {
    pub added: Vec<String>,
    pub removed: Vec<String>,
    pub rescanned: Vec<String>,
    pub parked: Vec<String>,
    pub deferred: BTreeMap<String, &'static str>,
    pub served_profiles: Vec<String>,
}
pub trait ProfileHost<T> {
    /// Only return after active work has drained and transports have stopped.
    fn retire(&mut self, name: &str, home: &Path, authority: &T) -> bool;
    fn prepare(&mut self, name: &str, home: &Path) -> Result<T, &'static str>;
    fn refresh(&mut self, name: &str, home: &Path, authority: &T) -> Result<(), &'static str>;
}
#[derive(Default)]
pub struct ProfileReconciler {
    signatures: BTreeMap<String, ProfileSignature>,
    pub ledger: PlatformChangeLedger,
}
impl ProfileReconciler {
    pub fn reconcile_served_profiles<T>(
        &mut self,
        owners: &mut SessionAuthorities<T>,
        active: &str,
        inventory: Result<BTreeMap<String, Candidate>, &'static str>,
        host: &mut impl ProfileHost<T>,
    ) -> Result<ReconcileReceipt, &'static str> {
        let wanted = inventory?;
        let mut known = BTreeMap::new();
        for profile in owners.local_bots(|_| false) {
            if profile.problem.is_some() || known.insert(profile.name, profile.home).is_some() {
                return Err("ambiguous served profiles");
            }
        }
        let launch = known.get(active).ok_or("launch profile not served")?;
        if !wanted
            .get(active)
            .is_some_and(|c| !c.parked && c.home == *launch)
        {
            return Err("launch profile cannot be retired");
        }
        let mut homes = BTreeSet::new();
        let mut result = ReconcileReceipt::default();
        for (name, c) in &wanted {
            if name != served_profile_name(&c.home)
                || !homes.insert(c.home.clone())
                || !c.home.is_absolute()
                || c.home.canonicalize().ok().as_ref() != Some(&c.home)
                || !c.home.is_dir()
            {
                return Err("invalid or duplicate profile home");
            }
            if c.parked {
                result.parked.push(name.clone());
            }
        }
        if owners.multiplexed {
            for (name, home) in &known {
                if name == active
                    || wanted
                        .get(name)
                        .is_some_and(|c| !c.parked && c.home == *home)
                {
                    continue;
                }
                if !owners
                    .for_home(home)
                    .is_some_and(|a| host.retire(name, home, a))
                {
                    result.deferred.insert(name.clone(), "retirement pending");
                    continue;
                }
                owners.remove(home)?;
                self.signatures.remove(name);
                self.ledger.forget(name);
                result.removed.push(name.clone());
            }
        }
        for (name, c) in wanted {
            if c.parked || result.deferred.contains_key(&name) {
                continue;
            }
            let Some(signature) = c.signature else {
                result.deferred.insert(name, "profile unreadable");
                continue;
            };
            if let Some(owner) = owners.for_home(&c.home) {
                if self.signatures.get(&name) == Some(&signature) {
                    continue;
                }
                if let Err(reason) = host.refresh(&name, &c.home, owner) {
                    result.deferred.insert(name, reason);
                    continue;
                }
                result.rescanned.push(name.clone());
            } else {
                if !owners.multiplexed || c.probe != OwnerProbe::Available {
                    result
                        .deferred
                        .insert(name, "exclusive ownership unavailable");
                    continue;
                }
                if owners.starting(|p| p == c.home).is_some() {
                    result.deferred.insert(name, "startup pending");
                    continue;
                }
                owners.add(c.home.clone(), None, Some(name.clone()))?;
                match host.prepare(&name, &c.home) {
                    Ok(owner) => owners.replace(&c.home, owner)?,
                    Err(reason) => {
                        owners.remove(&c.home)?;
                        result.deferred.insert(name, reason);
                        continue;
                    }
                }
                result.added.push(name.clone());
            }
            self.signatures.insert(name, signature);
        }
        result.served_profiles = owners
            .local_bots(|_| false)
            .into_iter()
            .map(|p| p.name)
            .collect();
        result.served_profiles.sort();
        Ok(result)
    }
}

crate::native::inputs::fields! {
    Params {
        follow,
        new_value ["new"] || "",
        old || "",
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Result {
        unreadable || {},
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Params {
        new_field ["new"] || "",
    }
}

crate::native::inputs::required! {
    Result {
        added,
        parked,
        removed,
        rescanned,
        served_profiles,
    }
}

crate::native::inputs::edits! {
    Result {
        setdefault_parked insert ["parked"] => [],
        setdefault_unreadable insert ["unreadable"] => {},
    }
}

crate::native::inputs::assign! {
    DbCounts {
        set_profile ["profile"],
        set_routing ["routing"],
    }
    Result {
        set_served_profiles ["served_profiles"],
    }
}

crate::native::inputs::checks! {
    Params {
        has_follow ["follow"] truthy,
    }
}

crate::native::inputs::normalized! {
    Params {
        name_strip ["name"] trim true true => "",
        new_field_strip ["new"] trim true true => "",
        old_strip ["old"] trim true true => "",
    }
}
