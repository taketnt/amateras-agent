use super::web_server::Fields;
pub fn strip_gateway_credentials(headers: &mut Fields, query: &mut Fields) {
    headers.retain(|k, _| {
        !matches!(
            k.to_ascii_lowercase().as_str(),
            "authorization"
                | "cookie"
                | "host"
                | "x-amateras-gateway-ticket"
                | "x-amateras-session-token"
                | "proxy-authorization"
        )
    });
    super::web_server_chat::strip_credentials(query);
    query.retain(|k, _| !k.eq_ignore_ascii_case("profile"));
}

pub fn matches_gateway_query_keys(value: &str) -> bool {
    matches!(
        value,
        "token" | "ticket" | "internal" | "display_ticket" | "attach" | "profile"
    )
}

pub const HOSTED_REQUEST_TIMEOUT_SECS: f64 = 60.0;
pub const UNKNOWN_PLUGIN_RESCAN_SECS: f64 = 10.0;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Plugin {
        api_file ["_api_file"],
        source,
    }
    Scope {
        extensions || {},
        state || {},
    }
}

crate::native::inputs::required! {
    Plugin {
        name,
    }
    Result {
        body,
        status,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    State {
        native_http_principal_or_plugin_ws_ticket_principal ["native_http_principal", "plugin_ws_ticket_principal"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    State {
        native_http_principal,
        plugin_ws_ticket_principal,
    }
}

crate::native::inputs::checks! {
    Plugin {
        has_api_file ["_api_file"] truthy,
        source_is_bundled ["source"] eq => "bundled",
    }
}
