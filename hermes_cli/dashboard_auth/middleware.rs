use super::{
    base::{Principal, Source},
    peer_pass, plugin_activation, public_paths,
};
use crate::hermes_cli::web_server::Route;
pub fn admit(
    route: &Route,
    principal: Option<&Principal>,
    origin: Option<&str>,
) -> Result<(), u16> {
    let (method, path) = (route.method, route.pattern);
    let Some(p) = principal else {
        return if public_paths::anonymous(method, path) {
            Ok(())
        } else {
            Err(401)
        };
    };
    if !p.valid() {
        return Err(401);
    }
    if (p.source == Source::Peer) != peer_pass::is_peer_path(path)
        || (p.source == Source::RoomGrant) != path.starts_with("/api/room-link/")
        || (p.source == Source::Webhook) != (path == "/api/cron/fire")
        || (p.source == Source::Activation
            && !plugin_activation::activation_route(method, path, origin))
        || (p.source == Source::SocketTicket && method != "WEBSOCKET")
    {
        return Err(403);
    }
    if p.source == Source::Session && !matches!(method, "GET" | "HEAD") && origin.is_none() {
        return Err(403);
    }
    if requires_local_owner(path)
        && !(p.source == Source::Native && p.local_owner && origin.is_none())
    {
        return Err(403);
    }
    Ok(())
}

pub fn requires_local_owner(path: &str) -> bool {
    path.starts_with("/api/webapp-access/") || path.starts_with("/api/gateway/migrate/")
}
