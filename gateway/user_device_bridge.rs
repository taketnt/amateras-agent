//! Local viewer device routing only. No remote execution, authorization grants or transport I/O.
use super::session_server_requests::{Scope, Viewer};
use std::collections::{BTreeMap, BTreeSet};
#[derive(Clone, PartialEq, Eq)]
pub struct Device {
    pub device_id: String,
    pub connection_id: String,
    pub off: bool,
    pub off_profiles: BTreeSet<String>,
    pub on_profiles: Option<BTreeSet<String>>,
}
impl Device {
    pub fn allows(&self, profile: &str) -> bool {
        !self.off
            && !self.device_id.trim().is_empty()
            && !profile.trim().is_empty()
            && !self.off_profiles.contains(profile)
            && self
                .on_profiles
                .as_ref()
                .is_none_or(|p| p.contains(profile))
    }
    fn whole_off(&self) -> bool {
        self.off && self.connection_id.is_empty()
    }
    fn narrow(&mut self, other: &Self) {
        self.off |= other.off;
        self.off_profiles.extend(other.off_profiles.iter().cloned());
        if let Some(new) = &other.on_profiles {
            if let Some(current) = self.on_profiles.as_mut() {
                current.retain(|p| new.contains(p));
            } else {
                self.on_profiles = Some(new.clone());
            }
        }
    }
}
#[derive(Clone, PartialEq, Eq)]
pub struct SessionDeviceRoute {
    pub scope: Scope,
    pub transport: u64,
    pub device_id: String,
    pub connection_id: String,
    revision: u64,
}
type SessionKey = (String, String);
fn key(s: &Scope) -> SessionKey {
    (s.profile.clone(), s.session.clone())
}
#[derive(Default)]
pub struct Routes {
    declarations: BTreeMap<u64, Device>,
    routes: BTreeMap<SessionKey, SessionDeviceRoute>,
    revision: u64,
    pub draining: bool,
}
impl Routes {
    /// Transport identifiers must be unique within this authority and never reused.
    pub fn declare(&mut self, transport: u64, device: Option<Device>) {
        let Some(device) = device else {
            self.declarations.remove(&transport);
            self.routes.retain(|_, r| r.transport != transport);
            return;
        };
        if device.whole_off() {
            self.routes
                .retain(|_, r| r.transport != transport && r.device_id != device.device_id);
            self.declarations
                .retain(|t, d| *t != transport && d.device_id != device.device_id);
            return;
        }
        for d in self.declarations.values_mut() {
            if d.device_id == device.device_id && d.connection_id == device.connection_id {
                d.narrow(&device);
            }
        }
        if !self.draining {
            self.declarations.insert(transport, device);
        }
        let declarations = &self.declarations;
        self.routes.retain(|_, route| {
            declarations.get(&route.transport).is_some_and(|d| {
                d.device_id == route.device_id
                    && d.connection_id == route.connection_id
                    && d.allows(&route.scope.profile)
            })
        });
    }
    pub fn release_session_devices(&mut self, scope: &Scope) {
        let k = key(scope);
        if self.routes.get(&k).is_some_and(|r| r.scope == *scope) {
            self.routes.remove(&k);
        }
    }
    pub fn note_connection(
        &mut self,
        viewer: &Viewer<'_>,
        local: bool,
    ) -> Option<SessionDeviceRoute> {
        let scope = viewer.scope;
        if !local {
            self.release_session_devices(scope);
            return None;
        }
        if self.draining || !viewer.attached || !viewer.respond || scope.session.trim().is_empty() {
            return None;
        }
        let d = self.declarations.get(&viewer.transport)?;
        if !d.allows(&scope.profile) {
            return None;
        }
        if let Some(old) = self.routes.get(&key(scope)) {
            if old.scope.stream_generation > scope.stream_generation {
                return None;
            }
            if old.scope == *scope && old.transport == viewer.transport {
                return Some(old.clone());
            }
        }
        self.revision = self.revision.checked_add(1)?;
        let route = SessionDeviceRoute {
            scope: scope.clone(),
            transport: viewer.transport,
            device_id: d.device_id.clone(),
            connection_id: d.connection_id.clone(),
            revision: self.revision,
        };
        self.routes.insert(key(scope), route.clone());
        Some(route)
    }
    pub fn bind_turn(&self, viewer: &Viewer<'_>, local: bool) -> Option<SessionDeviceRoute> {
        let route = self.routes.get(&key(viewer.scope))?;
        if !local
            || self.draining
            || !viewer.attached
            || !viewer.respond
            || route.transport != viewer.transport
            || route.scope != *viewer.scope
            || !self
                .declarations
                .get(&route.transport)?
                .allows(&route.scope.profile)
        {
            return None;
        }
        Some(route.clone())
    }
    /// Recheck the exact session, transport and declaration at the point of use.
    /// The caller must independently authorize each requested operation.
    pub fn still_bound(
        &self,
        binding: &SessionDeviceRoute,
        viewer: &Viewer<'_>,
        local: bool,
    ) -> bool {
        self.bind_turn(viewer, local).as_ref() == Some(binding)
    }
}
