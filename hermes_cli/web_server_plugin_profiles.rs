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
