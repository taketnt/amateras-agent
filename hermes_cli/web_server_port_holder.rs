use std::net::SocketAddr;
pub fn binds_overlap(held: SocketAddr, requested: SocketAddr) -> bool {
    held.port() == requested.port()
        && held.is_ipv4() == requested.is_ipv4()
        && (held.ip() == requested.ip()
            || held.ip().is_unspecified()
            || requested.ip().is_unspecified())
}
