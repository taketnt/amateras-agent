use crate::hermes_cli::web_server::Route;
pub const ROUTER: &[Route] = &[
    Route::new("WEBSOCKET", "/api/console", "console_ws").router("chat_ws"),
    Route::new("WEBSOCKET", "/api/pty", "pty_ws").router("chat_ws"),
    Route::new("WEBSOCKET", "/api/ws", "gateway_ws").router("chat_ws"),
    Route::new("WEBSOCKET", "/api/pub", "pub_ws").router("chat_ws"),
    Route::new("WEBSOCKET", "/api/events", "events_ws").router("chat_ws"),
];

crate::native::patterns::compiled!(VALID_CHANNEL_PATTERN, r#"^[A-Za-z0-9._-]{1,128}$"#);

crate::native::inputs::fields! {
    Msg {
        bytes,
        text,
        type_field ["type"],
    }
    Payload {
        line,
        type_field ["type"] || "",
    }
}

pub const CONSOLE_COMMAND_TIMEOUT_SECONDS: f64 = 60.0;
pub const CONSOLE_UNWIND_TIMEOUT_SECONDS: f64 = 10.0;
pub const CONSOLE_OUTPUT_LIMIT: usize = 50000;

crate::native::inputs::required! {
    Entry {
        pid,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Payload {
        line_or_command ["line", "command"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Data {
        session_id || "",
    }
    Entry {
        pid,
        session_id,
    }
}

crate::native::inputs::assign! {
    Frame {
        set_command ["command"],
        set_id ["id"],
        set_message ["message"],
        set_prompt ["prompt"],
    }
    ResolveKwargs {
        set_active_session_file ["active_session_file"],
        set_workspace_cwd ["workspace_cwd"],
    }
}

crate::native::inputs::checks! {
    Msg {
        type_is_websocket_disconnect ["type"] eq => "websocket.disconnect",
    }
}

crate::native::inputs::normalized! {
    Data {
        session_id_strip ["session_id"] trim true true => "",
    }
    Payload {
        command_strip ["command"] trim false true => "",
        type_field_strip_lower ["type"] trim_lower true true => "",
    }
}
