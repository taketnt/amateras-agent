//! Gateway socket ownership and bounded HTTP intake. The host supplies authentication.
use super::{
    drain_control,
    webapp_listener::{dial_origin, loopback_companion, specific_address},
};
use serde_json::Value;
use std::{
    io::{self, Read},
    net::{SocketAddr, TcpListener},
};
pub struct GatewayApiHandle {
    pub api_origin: String,
    pub socket: TcpListener,
    pub companion: Option<TcpListener>,
}
pub enum BindFailure {
    Primary(io::Error),
    Companion(io::Error),
}
pub fn start_gateway_api(
    address: SocketAddr,
    authenticated_boundary: bool,
) -> Result<GatewayApiHandle, BindFailure> {
    let ip = address.ip();
    if !ip.is_loopback()
        && (!authenticated_boundary || !(ip.is_unspecified() || specific_address(ip)))
    {
        return Err(BindFailure::Primary(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "non-local listener requires an authenticated boundary",
        )));
    }
    let socket = TcpListener::bind(address).map_err(BindFailure::Primary)?;
    socket.set_nonblocking(true).map_err(BindFailure::Primary)?;
    let port = socket.local_addr().map_err(BindFailure::Primary)?.port();
    let companion = if let Some(host) = loopback_companion(ip) {
        let listener =
            TcpListener::bind(SocketAddr::new(host, port)).map_err(BindFailure::Companion)?;
        listener
            .set_nonblocking(true)
            .map_err(BindFailure::Companion)?;
        Some(listener)
    } else {
        None
    };
    Ok(GatewayApiHandle {
        api_origin: dial_origin(ip, port),
        socket,
        companion,
    })
}
pub fn stop_gateway_api(handle: GatewayApiHandle) {
    drop(handle)
}
pub fn runtime_ready(descriptor: &Value, draining: bool) -> bool {
    descriptor["state"] == "ready" && !draining
}
pub fn restart_wait_read(
    descriptor: &Value,
    draining: bool,
    running: bool,
    method: &str,
    path: &str,
) -> bool {
    drain_control::restart_wait_read(
        drain_control::restart_wait_open(draining, running, descriptor),
        method,
        path,
    )
}
/// Read one already framed request, never the underlying keep-alive connection.
pub fn read_bounded_http_body(
    body: impl Read,
    length: Option<&str>,
    limit: usize,
) -> io::Result<Vec<u8>> {
    let invalid = || io::Error::new(io::ErrorKind::InvalidData, "invalid request body length");
    let len = length
        .map(|s| s.trim().parse::<usize>().map_err(|_| invalid()))
        .transpose()?;
    if len.is_some_and(|v| v > limit) {
        return Err(invalid());
    }
    let mut out = Vec::new();
    body.take((limit as u64).saturating_add(1))
        .read_to_end(&mut out)?;
    if out.len() > limit || len.is_some_and(|n| n != out.len()) {
        return Err(invalid());
    }
    Ok(out)
}
