use crate::hermes_cli::web_server::Route;
pub const ROUTER: &[Route] = &[
    Route::new("WEBSOCKET", "/api/console", "console_ws"),
    Route::new("WEBSOCKET", "/api/pty", "pty_ws"),
    Route::new("WEBSOCKET", "/api/ws", "gateway_ws"),
    Route::new("WEBSOCKET", "/api/pub", "pub_ws"),
    Route::new("WEBSOCKET", "/api/events", "events_ws"),
];
