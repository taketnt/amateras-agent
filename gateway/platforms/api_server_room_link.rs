//! Local routing boundary for room grants. No listener or relay is started.
use super::api_server_room_grants::{identifier, Reply, RoomGrants};
use serde_json::Value;
pub const ROOM_LINK_ROUTES: &[(&str, &str, &str)] = &[
    ("GET", "/v1/room-members/capabilities", "status"),
    ("POST", "/v1/room-members/grants/refresh", "dispatch"),
    ("POST", "/v1/room-members/grants/revoke", "status"),
    ("POST", "/v1/room-members/runs/close", "stop"),
    ("POST", "/v1/runs", "dispatch"),
    ("GET", "/v1/runs/{run_id}", "status"),
    ("POST", "/v1/runs/{run_id}/stop", "stop"),
    ("POST", "/v1/runs/{run_id}/approval", "approve"),
    ("POST", "/v1/runs/{run_id}/resolve-unknown", "approve"),
];
pub struct RoomLinkAdapter<'a> {
    pub grants: RoomGrants<'a>,
    pub max_request_bytes: usize,
}
impl RoomLinkAdapter<'_> {
    pub fn route<'a>(
        &self,
        method: &str,
        path: &'a str,
    ) -> Option<(&'static str, Option<&'a str>)> {
        let path = if let Some(rest) = path.strip_prefix("/p/") {
            let (profile, route) = rest.split_once('/')?;
            if profile != self.grants.profile {
                return None;
            }
            &rest[profile.len()..profile.len() + 1 + route.len()]
        } else {
            path
        };
        for &(verb, template, permission) in ROOM_LINK_ROUTES {
            if method != verb {
                continue;
            }
            if let Some((prefix, suffix)) = template.split_once("{run_id}") {
                if let Some(id) = path
                    .strip_prefix(prefix)
                    .and_then(|s| s.strip_suffix(suffix))
                {
                    if !id.contains('/') && identifier(&Value::String(id.to_owned())) {
                        return Some((permission, Some(id)));
                    }
                }
            } else if template == path {
                return Some((permission, None));
            }
        }
        None
    }
    /// A run lookup must bind the grant to the stored run scope as well.
    pub fn authorize(
        &self,
        method: &str,
        path: &str,
        authorization: &str,
        size: usize,
        now: f64,
        owns_run: impl FnOnce(&Value, &str) -> bool,
    ) -> Reply {
        if size > self.max_request_bytes {
            return Err((413, "input_too_large"));
        }
        let (permission, run) = self.route(method, path).ok_or((404, "not_found"))?;
        let claims = self
            .grants
            .room_run_claims(authorization, permission, now)?;
        if let Some(id) = run {
            if !owns_run(&claims, id) {
                return Err((403, "room_run_scope_mismatch"));
            }
        }
        Ok(claims)
    }
}
