//! Route verified, profile-prefixed callback requests to one live adapter.
//! Listener creation and signature verification remain with the host.
use crate::gateway::{
    parked_route_refusal::ParkedRouteRefused,
    platform_adapter::{RouteRequest, RouteResponse},
    run_adapters::{AdapterLifecycle, Ticket},
    session_authorities::SessionAuthorities,
};
use std::{collections::BTreeMap, path::Path};
pub fn is_wildcard_host(host: Option<&str>) -> bool {
    matches!(host.unwrap_or("").trim(), "" | "*" | "0.0.0.0" | "::")
}
pub fn listener_base_url(host: Option<&str>, port: u16) -> Option<String> {
    let host = if is_wildcard_host(host) {
        "127.0.0.1"
    } else {
        host?.trim()
    };
    let host = if host.contains(':') {
        let raw = host
            .strip_prefix('[')
            .and_then(|s| s.strip_suffix(']'))
            .unwrap_or(host);
        format!("[{}]", raw.parse::<std::net::Ipv6Addr>().ok()?)
    } else if host
        .bytes()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'.'))
    {
        host.to_owned()
    } else {
        return None;
    };
    Some(format!("http://{host}:{port}"))
}
fn valid_path(path: &str) -> bool {
    path.starts_with('/')
        && !path.contains(['\\', '?', '#', '%'])
        && !path.chars().any(char::is_control)
        && !path[1..]
            .split('/')
            .any(|part| matches!(part, "" | "." | ".."))
}
fn valid_profile(profile: &str) -> bool {
    !profile.is_empty()
        && profile != "default"
        && profile.len() <= 64
        && profile.as_bytes()[0].is_ascii_alphanumeric()
        && profile
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-'))
}
pub struct SharedIngress {
    routes: BTreeMap<(String, String), (Ticket, usize)>,
    base: Option<String>,
}
impl SharedIngress {
    pub fn new(listener: Option<(Option<&str>, u16)>) -> Result<Self, &'static str> {
        let base = listener
            .map(|(host, port)| listener_base_url(host, port).ok_or("invalid listener"))
            .transpose()?;
        Ok(Self {
            routes: BTreeMap::new(),
            base,
        })
    }
    pub fn publish_shared_ingress(
        &mut self,
        adapters: &mut AdapterLifecycle,
        ticket: &Ticket,
        path: &str,
        max_bytes: usize,
    ) -> Result<String, &'static str> {
        let profile = ticket.key().profile();
        if !valid_profile(profile)
            || !valid_path(path)
            || max_bytes == 0
            || adapters.active(ticket).is_none()
        {
            return Err("invalid ingress");
        }
        let key = (profile.to_owned(), path.to_owned());
        if self
            .routes
            .get(&key)
            .is_some_and(|(existing, _)| existing != ticket && adapters.active(existing).is_some())
        {
            return Err("duplicate ingress");
        }
        self.routes.insert(key, (ticket.clone(), max_bytes));
        Ok(format!(
            "{}/p/{profile}{path}",
            self.base.as_deref().unwrap_or("")
        ))
    }
    pub fn retire(&mut self, ticket: &Ticket) {
        self.routes.retain(|_, (owner, _)| owner != ticket)
    }
    pub fn dispatch_profile_ingress<T>(
        &self,
        adapters: &mut AdapterLifecycle,
        owners: &SessionAuthorities<T>,
        (retiring, parked): (impl Fn(&T) -> bool, impl Fn(&str) -> bool),
        mut request: RouteRequest,
        verify: impl FnOnce(&Path, &Ticket, &RouteRequest) -> bool,
        handle: impl FnOnce(&Path, &Ticket, RouteRequest) -> RouteResponse,
    ) -> Result<RouteResponse, IngressError> {
        let (profile, tail) = request
            .path
            .strip_prefix("/p/")
            .and_then(|s| s.split_once('/'))
            .ok_or(IngressError::Missing)?;
        let path = format!("/{tail}");
        if !valid_profile(profile) || !valid_path(&path) {
            return Err(IngressError::Missing);
        }
        if parked(profile) {
            return Err(IngressError::Parked);
        }
        let owner = owners
            .local_bots(retiring)
            .into_iter()
            .find(|p| p.name == profile && p.problem.is_none() && !p.retiring)
            .ok_or(IngressError::Missing)?;
        let (ticket, limit) = self
            .routes
            .get(&(profile.to_owned(), path.clone()))
            .ok_or(IngressError::Missing)?;
        if adapters.active(ticket).is_none() {
            return Err(IngressError::Missing);
        }
        if request.body.len() > *limit {
            return Err(IngressError::TooLarge);
        }
        if !verify(&owner.home, ticket, &request) {
            return Err(IngressError::Denied);
        }
        request.path = path;
        request.params.clear();
        Ok(handle(&owner.home, ticket, request))
    }
}
#[derive(Debug, PartialEq, Eq)]
pub enum IngressError {
    Missing,
    Parked,
    TooLarge,
    Denied,
}
impl IngressError {
    pub fn status(&self) -> u16 {
        match self {
            Self::Missing => 404,
            Self::Parked => ParkedRouteRefused::STATUS,
            Self::TooLarge => 413,
            Self::Denied => 403,
        }
    }
    pub fn headers(&self) -> &'static [(&'static str, &'static str)] {
        if self == &Self::Parked {
            &ParkedRouteRefused::HEADERS
        } else {
            &[]
        }
    }
}
