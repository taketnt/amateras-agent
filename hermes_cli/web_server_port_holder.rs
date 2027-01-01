use std::net::SocketAddr;
pub fn binds_overlap(held: SocketAddr, requested: SocketAddr) -> bool {
    held.port() == requested.port()
        && held.is_ipv4() == requested.is_ipv4()
        && (held.ip() == requested.ip()
            || held.ip().is_unspecified()
            || requested.ip().is_unspecified())
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    pub struct GatewayHolder {
        control_home: std::path::PathBuf,
        api_origin: String,
        pid: Option<i64>,
        webapp_state: String,
        webapp_reason: Option<String>,
        listener_address: String,
    }
}

crate::native::inputs::fields! {
    Response {
        ok,
        result,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Status {
        address,
        reason,
        state || "unknown",
    }
}
