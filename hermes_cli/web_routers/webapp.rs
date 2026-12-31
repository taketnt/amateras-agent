use crate::hermes_cli::web_server::{Kind, Param, Route};
pub const ROUTER: &[Route] = &[
    Route::new("WEBSOCKET", "/api/host-terminal", "host_terminal_ws").surface("host_terminal"),
    Route::new("POST", "/api/webapp/window-ticket", "issue_window_ticket"),
    Route::new(
        "POST",
        "/api/webapp/experiments/evaluate",
        "evaluate_experiments",
    ),
    Route::new("POST", "/api/webapp/socket-ticket", "issue_socket_ticket").params(&[
        Param::new("socket", Kind::Str, false),
        Param::new("profile", Kind::Str, false),
        Param::new("plugin", Kind::Str, false),
        Param::new("connection_id", Kind::Str, false),
    ]),
    Route::new("POST", "/webapp/window-session", "redeem_window_ticket"),
    Route::new("GET", "/webapp/launch", "launch_page"),
    Route::new("GET", "/webapp/window", "child_window_page"),
];
