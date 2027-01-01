//! Start listeners only on explicit request. An unavailable public address falls back to loopback.
use super::{
    run_api::{start_gateway_api, BindFailure, GatewayApiHandle},
    run_common::ShutdownState,
    webapp_listener::{configured_port, loopback_companion, DEFAULT_HOST},
};
use serde_json::Value;
use std::{
    io,
    net::SocketAddr,
    time::{Duration, Instant},
};
pub const WEBAPP_ADDRESS_WAIT_SECONDS: u64 = 20;
pub fn private_listener_port(config: &Value) -> io::Result<u16> {
    let port = &config["gateway"]["api_port"];
    if port.is_null() || port == "" || port == "0" || port.as_u64() == Some(0) {
        return Ok(0);
    }
    configured_port(port).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "gateway.api_port must be 0 or a port number (1-65535)",
        )
    })
}
pub struct Listener {
    pub api: GatewayApiHandle,
    pub webapp_error: Option<io::Error>,
}
pub fn start_gateway_runtime_api(
    config: &Value,
    web: Option<SocketAddr>,
    authenticated: bool,
    wait: Duration,
    state: impl Fn() -> ShutdownState,
    mut sleep: impl FnMut(Duration),
) -> io::Result<Option<Listener>> {
    let port = private_listener_port(config)?;
    let private = SocketAddr::new(DEFAULT_HOST, port);
    let started = Instant::now();
    let mut error = None;
    loop {
        if state().startup_should_abort() {
            return Ok(None);
        }
        let public = web.filter(|_| error.is_none());
        let addr = public.unwrap_or(private);
        match start_gateway_api(addr, public.is_some() && authenticated) {
            Ok(api) => {
                if state().startup_should_abort() {
                    return Ok(None);
                }
                return Ok(Some(Listener {
                    api,
                    webapp_error: error,
                }));
            }
            Err(failure) => {
                if state().startup_should_abort() {
                    return Ok(None);
                }
                let remaining = wait.saturating_sub(started.elapsed());
                match failure {
                    BindFailure::Primary(e)
                        if e.kind() == io::ErrorKind::AddrNotAvailable
                            && public.is_some()
                            && loopback_companion(addr.ip()).is_some()
                            && !remaining.is_zero() =>
                    {
                        sleep(remaining.min(Duration::from_millis(500)))
                    }
                    BindFailure::Primary(e) | BindFailure::Companion(e) => {
                        if public.is_none() {
                            return Err(e);
                        }
                        error = Some(e)
                    }
                }
            }
        }
    }
}

crate::native::failure::named! {
    ApiPortError: ["ValueError", "Exception"],
}

pub const WEBAPP_ADDRESS_POLL_SECONDS: f64 = 0.5;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Section {
        api_port,
    }
}
