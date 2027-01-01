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

/// Read one framed body. Keep malformed framing separate from the size limit.
pub fn read_web_body(
    reader: impl Read,
    declared: Option<usize>,
    limit: usize,
) -> Result<Vec<u8>, u16> {
    if declared.is_some_and(|n| n > limit) {
        return Err(413);
    }
    let mut out = Vec::new();
    reader
        .take((limit as u64).saturating_add(1))
        .read_to_end(&mut out)
        .map_err(|_| 400u16)?;
    if out.len() > limit {
        return Err(413);
    }
    if declared.is_some_and(|n| n != out.len()) {
        return Err(400);
    }
    Ok(out)
}

/// Adapt a framed HTTP request. The caller verifies credentials on this exact request.
/// WebSocket upgrades are handled by the socket transport, never by this JSON adapter.
pub fn dispatch_web_http(
    app: &crate::hermes_cli::web_server_app::App,
    request: &mut tiny_http::Request,
    principal: Option<&crate::hermes_cli::dashboard_auth::base::Principal>,
    host: &dyn crate::hermes_cli::web_deps::Host,
) -> Result<Value, u16> {
    let method = request.method().as_str().to_owned();
    let target = request.url().to_owned();
    let single = |name: &'static str| -> Result<Option<String>, u16> {
        let mut matches = request.headers().iter().filter(|h| h.field.equiv(name));
        let first = matches.next().map(|h| h.value.as_str().to_owned());
        if matches.next().is_some() {
            return Err(400);
        }
        Ok(first)
    };
    if method == "WEBSOCKET" || single("Upgrade")?.is_some() {
        return Err(426);
    }
    let authority = single("Host")?.ok_or(400u16)?;
    let origin = single("Origin")?;
    let length = single("Content-Length")?;
    let content_type = single("Content-Type")?;
    if single("Transfer-Encoding")?.is_some() && length.is_some() {
        return Err(400);
    }
    for key in ["Authorization", "Cookie"] {
        single(key)?;
    }
    let input = crate::hermes_cli::web_server_app::Request {
        method: &method,
        target: &target,
        host: &authority,
        origin: origin.as_deref(),
        length: length.as_deref(),
        content_type: content_type.as_deref(),
        principal,
    };
    app.dispatch(input, request.as_reader(), host)
}

impl GatewayApiHandle {
    /// Use a stream accepted on this gateway's existing listener.
    pub fn accept_interactive(
        &self,
        stream: std::net::TcpStream,
        tickets: &super::runtime_bootstrap::TicketStore,
    ) -> Result<
        (
            crate::tui_gateway::ws::Socket,
            super::runtime_bootstrap::Grant,
        ),
        &'static str,
    > {
        let local = stream.local_addr().map_err(|_| "missing address")?;
        if !std::iter::once(&self.socket)
            .chain(self.companion.iter())
            .any(|listener| {
                listener.local_addr().is_ok_and(|bound| {
                    bound.port() == local.port()
                        && (bound.ip() == local.ip()
                            || bound.ip().is_unspecified() && bound.is_ipv4() == local.is_ipv4())
                })
            })
        {
            return Err("wrong listener");
        }
        crate::tui_gateway::ws::Socket::accept(stream, tickets)
    }
}

crate::native::inputs::fields! {
    Message {
        more_body => false,
        type_field ["type"],
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Scope {
        client,
        method,
        path,
    }
}

crate::native::inputs::required! {
    Descriptor {
        state,
    }
    Grant {
        profile_id,
        subject,
    }
    Scope {
        path,
        type_field ["type"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Grant {
        refuse_restart_wait,
        via,
    }
}

crate::native::inputs::assign! {
    Scope {
        set_app ["app"],
    }
}

crate::native::inputs::checks! {
    Message {
        type_is_websocket_accept ["type"] eq => "websocket.accept",
    }
    Scope {
        method_is_not_post ["method"] ne => "POST",
    }
}
