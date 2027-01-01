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

crate::native::inputs::selectors! {
    @module alternatives;
    Info {
        viewer_id_or_user_id ["viewer_id", "user_id"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Info {
        admitted_with,
        provider,
        user_id || "viewer",
        viewer_id,
    }
}

crate::native::inputs::assign! {
    Allowed {
        set_at ["at"],
        set_input ["input"],
    }
    Held {
        set_ever ["ever"],
    }
    Stamped {
        set_at ["at"],
    }
}

crate::native::inputs::checks! {
    Info {
        provider_is_not_bot_desktop ["provider"] ne => "bot-desktop",
    }
    Message {
        type_is_websocket_disconnect ["type"] eq => "websocket.disconnect",
    }
}
