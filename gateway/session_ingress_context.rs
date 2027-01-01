//! Profile-scoped native input provenance. Transport IDs are opaque
//! non-secret fingerprints. Relay credentials and adapters are never copied.
use super::session_contract::{AuthorityRefusal, SessionResult};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};
fn mismatch() -> AuthorityRefusal {
    AuthorityRefusal::new("profile_mismatch")
}
fn denied() -> AuthorityRefusal {
    AuthorityRefusal::new("permission_denied")
}
fn home(path: &Path) -> SessionResult<PathBuf> {
    path.canonicalize()
        .ok()
        .filter(|p| p.is_dir())
        .ok_or_else(mismatch)
}
pub struct TransportHomes {
    primary: String,
    multiplex: bool,
    homes: BTreeMap<String, PathBuf>,
    connectors: BTreeMap<(String, String), String>,
}
impl TransportHomes {
    pub fn new(primary: &str, multiplex: bool) -> Self {
        Self {
            primary: primary.into(),
            multiplex,
            homes: BTreeMap::new(),
            connectors: BTreeMap::new(),
        }
    }
    pub fn register_transport_home(&mut self, profile: &str, path: &Path) -> SessionResult<()> {
        let canonical = home(path)?;
        if profile.is_empty()
            || (!self.multiplex && profile != self.primary)
            || self
                .homes
                .iter()
                .any(|(k, p)| (k == profile) != (p == &canonical))
        {
            return Err(mismatch());
        }
        self.homes.insert(profile.into(), canonical);
        Ok(())
    }
    pub fn bind_connector(
        &mut self,
        profile: &str,
        platform: &str,
        fingerprint: &str,
    ) -> SessionResult<()> {
        if !self.homes.contains_key(profile)
            || platform.is_empty()
            || fingerprint.trim().is_empty()
            || fingerprint.chars().any(char::is_control)
        {
            return Err(mismatch());
        }
        self.connectors
            .insert((profile.into(), platform.into()), fingerprint.into());
        Ok(())
    }
    fn binding(
        &self,
        profile: Option<&str>,
        source: &Value,
        routes: &[(u32, String)],
    ) -> SessionResult<Value> {
        if source["delivered_via_upstream_relay"] == true {
            return Err(denied());
        }
        let platform = source["platform"].as_str().ok_or_else(denied)?;
        let owner = profile.unwrap_or(&self.primary);
        let transport = self.homes.get(owner).ok_or_else(mismatch)?;
        let connector = self
            .connectors
            .get(&(owner.to_owned(), platform.into()))
            .ok_or_else(denied)?;
        let requested = source["profile"].as_str().filter(|s| !s.is_empty());
        let runtime = if !self.multiplex {
            if requested.is_some() {
                return Err(mismatch());
            }
            owner
        } else {
            if !self.homes.contains_key(&self.primary) {
                return Err(mismatch());
            }
            let chosen = if let Some(name) = requested
                .filter(|_| matches!(platform, "webhook" | "api_server" | "msgraph_webhook"))
            {
                name
            } else if let Some(rank) = routes.iter().map(|r| r.0).max() {
                let mut best = routes.iter().filter(|r| r.0 == rank);
                let selected = best.next().ok_or_else(mismatch)?.1.as_str();
                if best.next().is_some() {
                    return Err(AuthorityRefusal::new("admission_conflict"));
                }
                selected
            } else {
                owner
            };
            if requested.unwrap_or(&self.primary) != chosen {
                return Err(mismatch());
            }
            chosen
        };
        let target = self.homes.get(runtime).ok_or_else(mismatch)?;
        if home(transport)? != *transport || home(target)? != *target {
            return Err(mismatch());
        }
        let mut v = json!({"transport_home":transport,"runtime_home":target,"platform":platform,"connector":connector});
        if self.multiplex {
            v["transport_profile"] = json!(profile)
        }
        Ok(v)
    }
    /// Routes have already been matched by the host against the current source.
    pub fn capture_provenance(
        &self,
        source: &Value,
        profile: Option<&str>,
        callback_home: &Path,
        connector: &str,
        routes: &[(u32, String)],
    ) -> SessionResult<Value> {
        let v = self.binding(profile, source, routes)?;
        if v["transport_home"] != json!(home(callback_home)?) || v["connector"] != connector {
            return Err(denied());
        }
        Ok(v)
    }
    pub fn restore_provenance(
        &self,
        source: &Value,
        stored: &Value,
        routes: &[(u32, String)],
    ) -> SessionResult<PathBuf> {
        if !stored.is_object() || stored.get("relay").is_some() {
            return Err(denied());
        }
        let expected = self.binding(stored["transport_profile"].as_str(), source, routes)?;
        if stored != &expected {
            return Err(mismatch());
        }
        Ok(PathBuf::from(
            expected["runtime_home"].as_str().ok_or_else(mismatch)?,
        ))
    }
    pub fn reauthorize_roles(
        &self,
        source: &Value,
        stored: &Value,
        routes: &[(u32, String)],
        direct: bool,
        check: impl FnOnce(&Value, &Path) -> bool,
    ) -> SessionResult<(bool, bool)> {
        if source["role_authorized"] != true {
            return Ok((false, false));
        }
        self.restore_provenance(source, stored, routes)?;
        if direct {
            return Ok((true, false));
        }
        let transport = Path::new(stored["transport_home"].as_str().ok_or_else(mismatch)?);
        if !check(source, transport) {
            return Err(denied());
        }
        self.restore_provenance(source, stored, routes)?;
        Ok((true, true))
    }
}

crate::native::inputs::required! {
    Provenance {
        transport_home,
    }
    Source {
        is_bot,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Provenance {
        relay ["relay"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Provenance {
        transport_profile,
    }
}

crate::native::inputs::assign! {
    Provenance {
        set_relay ["relay"],
        set_transport_profile ["transport_profile"],
    }
}
