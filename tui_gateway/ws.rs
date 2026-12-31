//! Native loopback WebSocket transport. No browser cookies or query credentials.
use super::{
    contracts::base::PROTOCOL, method_ctx::Handler, session_transports::Transport,
    transport::MAX_FRAME,
};
use crate::gateway::runtime_bootstrap::{Grant, TicketStore};
use serde_json::Value;
use std::{net::TcpStream, time::Duration};
use tungstenite::{
    handshake::server::{ErrorResponse, Request, Response},
    http::StatusCode,
    protocol::WebSocketConfig,
    Message, WebSocket,
};
fn single<'a>(request: &'a Request, key: &str) -> Option<&'a str> {
    let mut values = request.headers().get_all(key).iter();
    let first = values.next()?.to_str().ok()?;
    values.next().is_none().then_some(first)
}
fn credential<'a>(request: &'a Request, host: &str) -> Option<&'a str> {
    if request.uri().scheme().is_some()
        || request.uri().authority().is_some()
        || request.uri().path_and_query().map(|p| p.as_str()) != Some("/api/ws")
        || single(request, "host")? != host
        || [
            "origin",
            "authorization",
            "cookie",
            "transfer-encoding",
            "content-length",
        ]
        .iter()
        .any(|k| request.headers().contains_key(*k))
    {
        return None;
    }
    let mut protocols = single(request, "sec-websocket-protocol")?
        .split(',')
        .map(str::trim);
    if protocols.next()? != PROTOCOL {
        return None;
    }
    let token = protocols.next()?;
    (protocols.next().is_none()
        && token.len() == 43
        && token
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')))
    .then_some(token)
}
pub struct Socket {
    ws: WebSocket<TcpStream>,
    subject: String,
    profile: String,
    instance: String,
    host_scoped: bool,
}
impl Socket {
    pub(crate) fn accept(
        stream: TcpStream,
        tickets: &TicketStore,
    ) -> Result<(Self, Grant), &'static str> {
        let local = stream.local_addr().map_err(|_| "missing address")?;
        if !local.ip().is_loopback() || !stream.peer_addr().is_ok_and(|p| p.ip().is_loopback()) {
            return Err("local peers only");
        }
        stream
            .set_nonblocking(false)
            .map_err(|_| "socket unavailable")?;
        let timeout = Some(Duration::from_secs(10));
        stream
            .set_read_timeout(timeout)
            .and_then(|_| stream.set_write_timeout(timeout))
            .map_err(|_| "socket timeout unavailable")?;
        let mut grant = None;
        #[allow(clippy::result_large_err)]
        let callback =
            |request: &Request, mut response: Response| -> Result<Response, ErrorResponse> {
                grant = credential(request, &local.to_string())
                    .and_then(|ticket| tickets.redeem(ticket, None, "interactive").ok());
                if grant.is_none() {
                    let mut failure = ErrorResponse::new(None);
                    *failure.status_mut() = StatusCode::FORBIDDEN;
                    return Err(failure);
                }
                response.headers_mut().insert(
                    "sec-websocket-protocol",
                    PROTOCOL.parse().expect("fixed protocol"),
                );
                Ok(response)
            };
        let config = WebSocketConfig::default()
            .max_message_size(Some(MAX_FRAME))
            .max_frame_size(Some(MAX_FRAME))
            .max_write_buffer_size(MAX_FRAME * 2);
        let ws = tungstenite::accept_hdr_with_config(stream, callback, Some(config))
            .map_err(|_| "websocket handshake rejected")?;
        ws.get_ref()
            .set_read_timeout(Some(Duration::from_millis(250)))
            .map_err(|_| "read timeout unavailable")?;
        let grant = grant.ok_or("bootstrap required")?;
        Ok((
            Self {
                ws,
                subject: grant.subject.clone(),
                profile: grant.profile_id.clone(),
                instance: grant.instance_id.clone(),
                host_scoped: grant.scope == "host",
            },
            grant,
        ))
    }
    fn send(&mut self, value: &Value) -> Result<(), &'static str> {
        let text = value.to_string();
        if text.len() > MAX_FRAME {
            return Err("reply too large");
        }
        self.ws
            .send(Message::Text(text.into()))
            .map_err(|_| "websocket write failed")
    }
    pub fn serve(
        mut self,
        link: &mut Transport,
        host: &mut impl Handler,
    ) -> Result<(), &'static str> {
        if !super::ws_legacy_fallback::interactive(&link.actor)
            || link.actor.subject() != self.subject
            || link.actor.profile() != self.profile
            || link.actor.host_scoped() != self.host_scoped
            || link.description["instance_id"] != self.instance
        {
            return Err("transport binding mismatch");
        }
        let result = self.run(link, host);
        link.close();
        let _ = self.ws.close(None);
        result
    }
    fn run(&mut self, link: &mut Transport, host: &mut impl Handler) -> Result<(), &'static str> {
        let start = std::time::Instant::now();
        let mut last_seen = start;
        let mut last_ping = start;
        self.send(&link.ready())?;
        loop {
            for _ in 0..64 {
                let Some(frame) = link
                    .poll(host, start.elapsed().as_secs())
                    .map_err(|_| "invalid outgoing frame")?
                else {
                    break;
                };
                self.send(&frame)?
            }
            if last_seen.elapsed() >= Duration::from_secs(90) {
                return Err("idle websocket");
            }
            if last_ping.elapsed() >= Duration::from_secs(30) {
                self.ws
                    .send(Message::Ping(Default::default()))
                    .map_err(|_| "websocket write failed")?;
                last_ping = std::time::Instant::now()
            }
            let frame = match self.ws.read() {
                Ok(frame) => frame,
                Err(tungstenite::Error::Io(e))
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    ) =>
                {
                    continue
                }
                Err(_) => return Err("websocket read failed"),
            };
            last_seen = std::time::Instant::now();
            match frame {
                Message::Text(text) => {
                    if let Some(frame) = link.receive(host, &text, start.elapsed().as_secs()) {
                        self.send(&frame)?
                    }
                }
                Message::Close(_) => return Ok(()),
                Message::Ping(_) => self.ws.flush().map_err(|_| "websocket write failed")?,
                Message::Pong(_) => {}
                _ => return Err("text frames required"),
            }
        }
    }
}
