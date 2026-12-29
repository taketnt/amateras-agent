//! Listener setup for explicitly configured platform webhooks.
use std::{
    io::{self, ErrorKind},
    net::SocketAddr,
    time::Duration,
};
pub fn has_live_listener(result: io::Result<()>) -> bool {
    !matches!(result,Err(e) if e.kind()==ErrorKind::ConnectionRefused)
}
pub fn start_tcp_site<T>(
    addr: SocketAddr,
    mut bind: impl FnMut(SocketAddr, Option<bool>) -> io::Result<T>,
    probe: impl FnOnce(SocketAddr, Duration) -> io::Result<()>,
    unregister: impl FnOnce(),
) -> io::Result<T> {
    let exclusive = cfg!(target_os = "macos");
    match bind(addr, exclusive.then_some(false)) {
        Err(e) if exclusive && e.kind() == ErrorKind::AddrInUse && !addr.ip().is_unspecified() => {
            if has_live_listener(probe(addr, Duration::from_secs(1))) {
                return Err(e);
            }
            unregister();
            bind(addr, Some(true))
        }
        outcome => outcome,
    }
}
