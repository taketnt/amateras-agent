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
