use crate::hermes_cli::web_server::{Kind, Param, Route};
pub const ROUTER: &[Route] = &[
    Route::new("WEBSOCKET", "/api/host-terminal", "host_terminal_ws")
        .router("webapp")
        .surface("host_terminal"),
    Route::new("POST", "/api/webapp/window-ticket", "issue_window_ticket").router("webapp"),
    Route::new(
        "POST",
        "/api/webapp/experiments/evaluate",
        "evaluate_experiments",
    )
    .router("webapp"),
    Route::new("POST", "/api/webapp/socket-ticket", "issue_socket_ticket")
        .router("webapp")
        .params(&[
            Param::new("socket", Kind::Str, false).fallback(""),
            Param::new("profile", Kind::Str, false),
            Param::new("plugin", Kind::Str, false),
            Param::new("connection_id", Kind::Str, false),
        ]),
    Route::new("POST", "/webapp/window-session", "redeem_window_ticket").router("webapp"),
    Route::new("GET", "/webapp/launch", "launch_page").router("webapp"),
    Route::new("GET", "/webapp/window", "child_window_page").router("webapp"),
];

crate::native::inputs::fields! {
    Body {
        experiments,
    }
    Params {
        channel,
        query,
        route,
        ticket,
    }
}

pub const WINDOW_TICKET_TTL_SECONDS: usize = 30;
pub const LAUNCH_TICKET_TTL_SECONDS: usize = 60;
pub const MAX_WINDOW_TICKETS: usize = 128;

crate::native::inputs::required! {
    Identity {
        provider,
        user_id,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Identity {
        issuer => "",
    }
}

crate::native::inputs::assign! {
    Extra {
        set_connection_id ["connection_id"],
        set_plugin ["plugin"],
        set_profile_home ["profile_home"],
        set_remote_profile ["remote_profile"],
        set_sign_in ["sign_in"],
    }
    Payload {
        set_connection_id ["connection_id"],
        set_plugin ["plugin"],
    }
}
