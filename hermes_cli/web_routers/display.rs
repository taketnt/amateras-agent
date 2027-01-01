use crate::hermes_cli::web_server::Route;
pub const ROUTER: &[Route] =
    &[Route::new("WEBSOCKET", "/api/display/ws", "display_ws").router("display")];

crate::native::inputs::fields! {
    Message {
        bytes,
        code,
        type_field ["type"],
    }
}

pub const ACTIVITY_STAMP_S: f64 = 60.0;
pub const LEASE_REFRESH_S: f64 = 0.25;

crate::native::inputs::required! {
    Allowed {
        at,
        input,
    }
    Held {
        ever,
    }
    Stamped {
        at,
    }
}
