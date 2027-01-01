use super::web_server::Fields;
/// Remove transport-only credentials before handing a socket to an application.
pub fn strip_credentials(query: &mut Fields) {
    query.retain(|key, _| !is_transport_field(key))
}
pub fn is_transport_field(key: &str) -> bool {
    matches!(
        key.to_ascii_lowercase().as_str(),
        "token" | "ticket" | "internal" | "display_ticket" | "attach" | "access_token"
    )
}

pub fn matches_wildcard_hosts(value: &str) -> bool {
    matches!(value, "0.0.0.0" | "::")
}

crate::native::inputs::fields! {
    Msg {
        bytes,
        text,
        type_field ["type"],
    }
}

pub const PTY_READ_CHUNK_TIMEOUT: f64 = 0.2;
pub const PTY_IDLE_BACKOFF: f64 = 0.05;
pub const CONSOLE_EXECUTOR_MAX_WORKERS: usize = 4;

crate::native::inputs::required! {
    Grant {
        subject,
    }
    Info {
        issuer,
        profile_home,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Info {
        issuer,
        profile_home,
        provider,
        user_id,
    }
}

crate::native::inputs::assign! {
    Kwargs {
        set_active_session_file ["active_session_file"],
        set_workspace_cwd ["workspace_cwd"],
    }
}

crate::native::inputs::checks! {
    Info {
        has_issuer ["issuer"] truthy,
        has_profile_home ["profile_home"] truthy,
        provider_is_bot_desktop ["provider"] eq => "bot-desktop",
    }
    Msg {
        type_is_websocket_disconnect ["type"] eq => "websocket.disconnect",
    }
}
