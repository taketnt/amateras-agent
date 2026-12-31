use super::web_server::Fields;
/// Remove transport-only credentials before handing a socket to an application.
pub fn strip_credentials(query: &mut Fields) {
    query.retain(|key, _| {
        !matches!(
            key.to_ascii_lowercase().as_str(),
            "token" | "ticket" | "internal" | "display_ticket" | "attach" | "access_token"
        )
    })
}
