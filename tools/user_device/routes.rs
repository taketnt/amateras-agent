//! Grants are opaque host references. They never replace per-operation consent.
use crate::gateway::session_server_requests::Viewer;
pub use crate::gateway::user_device_bridge::{Routes, SessionDeviceRoute};
use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceRequestError {
    Unauthorized,
    Disconnected,
    Invalid,
    Cancelled,
    OutcomeUnknown,
}
pub type DeviceResult<T> = Result<T, DeviceRequestError>;
#[derive(Clone)]
pub struct DeviceRoute {
    pub(super) route: SessionDeviceRoute,
    pub(super) owner: String,
    pub(super) task: String,
}
impl DeviceRoute {
    pub fn bind(
        routes: &Routes,
        viewer: &Viewer<'_>,
        local: bool,
        task: &str,
        authenticated_owner: impl FnOnce(&SessionDeviceRoute) -> Option<String>,
    ) -> Option<Self> {
        let route = routes.bind_turn(viewer, local)?;
        let owner = authenticated_owner(&route)?;
        if owner.trim().is_empty()
            || task.trim().is_empty()
            || route.connection_id.trim().is_empty()
        {
            return None;
        }
        Some(Self {
            route,
            owner,
            task: task.into(),
        })
    }
    pub fn connected(&self, routes: &Routes, viewer: &Viewer<'_>, local: bool) -> bool {
        routes.still_bound(&self.route, viewer, local)
    }
    pub fn device_id(&self) -> &str {
        &self.route.device_id
    }
    pub fn task_id(&self) -> &str {
        &self.task
    }
    pub fn profile(&self) -> &str {
        &self.route.scope.profile
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct GrantHandle(pub u64);
#[derive(Default)]
pub struct GrantBook {
    session: Option<(GrantHandle, Instant)>,
    kept: Vec<GrantHandle>,
}
impl GrantBook {
    pub fn session_grant(&mut self, now: Instant) -> Option<GrantHandle> {
        if self.session.is_some_and(|(_, until)| now >= until) {
            self.session = None;
        }
        self.session.map(|(g, _)| g)
    }
    pub fn keep_session(&mut self, g: GrantHandle, expires: Option<u64>, now: Instant) {
        let ttl = Duration::from_secs(expires.filter(|s| *s > 0).unwrap_or(43200));
        self.session = now.checked_add(ttl).map(|until| (g, until));
    }
    pub fn keep_for_background(&mut self, g: GrantHandle) {
        if !self.kept.contains(&g) {
            self.kept.push(g);
        }
    }
    pub fn standing(&mut self, now: Instant) -> Option<GrantHandle> {
        self.session_grant(now)
            .or_else(|| self.kept.last().copied())
    }
    pub fn drop_grant(&mut self, g: Option<GrantHandle>) {
        if g.is_none() || self.session.is_some_and(|(s, _)| Some(s) == g) {
            self.session = None;
        }
        self.kept.retain(|s| g.is_some() && Some(*s) != g);
    }
}
pub struct CallGrant {
    active: Option<GrantHandle>,
    renewed: bool,
}
impl CallGrant {
    pub fn new(handle: GrantHandle) -> Self {
        Self {
            active: Some(handle),
            renewed: false,
        }
    }
    pub fn current(&self) -> Option<GrantHandle> {
        self.active
    }
    pub fn release(&mut self) -> Option<GrantHandle> {
        self.active.take()
    }
    pub fn reauthorize(
        &mut self,
        confirm: impl FnOnce() -> Option<GrantHandle>,
    ) -> Option<GrantHandle> {
        if self.renewed || self.active.is_none() {
            return None;
        }
        self.renewed = true;
        let new = confirm()?;
        self.active = Some(new);
        Some(new)
    }
}
pub struct MachineShell {
    pub env_task: String,
    pub chain: Vec<String>,
    pub cwd: String,
}
impl MachineShell {
    pub fn machine_shell_chain(&self, task: &str) -> &[String] {
        if task == self.env_task {
            &self.chain
        } else {
            &[]
        }
    }
}
#[derive(Default)]
pub struct EnvRoutes(BTreeMap<(String, String), DeviceRoute>);
impl EnvRoutes {
    pub fn set_env_route(&mut self, key: &str, binding: DeviceRoute) {
        self.0
            .insert((binding.profile().into(), key.into()), binding);
    }
    pub fn route_for_env_key(&self, profile: &str, key: &str) -> Option<&DeviceRoute> {
        self.0.get(&(profile.into(), key.into()))
    }
    pub fn forget_route(&mut self, binding: &DeviceRoute) {
        self.0
            .retain(|_, b| b.route != binding.route || b.owner != binding.owner);
    }
}
