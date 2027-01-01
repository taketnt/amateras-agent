//! Map canonical profile homes to session authorities and advertise ready capabilities.
use super::{run_runtime_init::Lifecycle, session_authorities::SessionAuthorities};
use serde_json::{json, Value};
use std::{
    collections::HashSet,
    io,
    path::{Path, PathBuf},
};
pub fn reserved_profile_homes(
    primary: &str,
    launch: &Path,
    multiplex: bool,
    profiles: &[(String, PathBuf)],
) -> io::Result<Vec<(String, PathBuf)>> {
    let launch = launch.canonicalize()?;
    let first = if primary.is_empty() {
        "default"
    } else {
        primary
    };
    let mut out = vec![(first.to_owned(), launch.clone())];
    let mut seen = HashSet::from([launch]);
    if multiplex {
        for (name, home) in profiles {
            let home = home.canonicalize()?;
            if seen.insert(home.clone()) {
                if name.is_empty() || out.iter().any(|(n, _)| n == name) {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "duplicate or empty profile",
                    ));
                }
                out.push((name.clone(), home));
            }
        }
    }
    Ok(out)
}
pub struct Runtime<T> {
    pub descriptor: Value,
    pub authorities: SessionAuthorities<T>,
}
impl<T> Runtime<T> {
    pub fn new(launch: PathBuf, multiplexed: bool) -> Self {
        Self {
            descriptor: json!({"state":"starting","parked_profiles":{}}),
            authorities: SessionAuthorities::new(launch, multiplexed),
        }
    }
    pub fn park_profile(&mut self, name: &str, reason: &str) {
        self.descriptor["parked_profiles"][name] =
            json!(reason.chars().take(500).collect::<String>())
    }
    pub fn unpark_profile(&mut self, name: &str) {
        if let Some(m) = self.descriptor["parked_profiles"].as_object_mut() {
            m.remove(name);
        }
    }
    pub fn profile_parked(&self, name: &str) -> bool {
        !name.is_empty() && self.descriptor["parked_profiles"].get(name).is_some()
    }
    pub fn publish_gateway_runtime_ready(
        &mut self,
        state: &Lifecycle,
        listener_alive: bool,
        enabled: &[&str],
        mut resume: impl FnMut(&T),
        retiring: impl Fn(&T) -> bool,
    ) -> Result<(), &'static str> {
        if !listener_alive || !state.running || state.shutdown.startup_should_abort() {
            return Err("gateway stopped before session API readiness");
        }
        self.descriptor["state"] = json!("ready");
        self.descriptor["capabilities"] = json!([
            "session-authority-v1",
            "durable-admission-v1",
            "event-replay-v1"
        ]
        .into_iter()
        .filter(|name| enabled.contains(name))
        .collect::<Vec<_>>());
        for owner in self.authorities.serving(retiring) {
            resume(owner)
        }
        Ok(())
    }
}

crate::native::failure::named! {
    ProfileOwnershipRetained: ["RuntimeError", "Exception"],
}

pub const TURN_SETTLE_SECONDS: f64 = 45.0;
pub const STOP_TAIL_RESERVE_SECONDS: f64 = 10.0;
pub const INBOUND_STOP_SECONDS: f64 = 10.0;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Descriptor {
        drain_reason,
        parked_profiles || {},
    }
}

crate::native::inputs::edits! {
    Descriptor {
        setdefault_parked_profiles insert ["parked_profiles"] => {},
    }
}

crate::native::inputs::assign! {
    Descriptor {
        set_served_profiles ["served_profiles"],
    }
}
