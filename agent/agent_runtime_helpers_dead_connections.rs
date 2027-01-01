use std::{io::ErrorKind, net::TcpStream};
/// Only for a pool-owned socket already configured for nonblocking I/O.
pub fn socket_is_dead(nonblocking: &TcpStream) -> bool {
    match nonblocking.peek(&mut [0u8; 1]) {
        Ok(n) => n == 0,
        Err(e) => !matches!(
            e.kind(),
            ErrorKind::WouldBlock | ErrorKind::Interrupted | ErrorKind::TimedOut
        ),
    }
}
pub trait ClientPool {
    fn dead_socket_count(&self) -> usize;
    fn invalidate(&self);
}
pub fn cleanup_dead_connections<C: ClientPool>(primary: Option<&C>, request: Option<&C>) -> bool {
    let distinct = request.filter(|c| !primary.is_some_and(|p| std::ptr::eq(p, *c)));
    let dead: Vec<_> = [primary, distinct]
        .into_iter()
        .flatten()
        .filter(|c| c.dead_socket_count() > 0)
        .collect();
    for pool in &dead {
        pool.invalidate()
    }
    !dead.is_empty()
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cache {
        client,
    }
}
