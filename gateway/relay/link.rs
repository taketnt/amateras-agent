//! Read-only projections for explicitly configured relays. No account codes or portal calls.
use super::transport::Endpoint;
use serde_json::{json, Value};
use std::collections::BTreeSet;
pub const CONTROL_TIMEOUT_S: u64 = 15;
pub fn relay_channel_view(
    endpoint: Option<&Endpoint>,
    allow_direct: bool,
) -> (BTreeSet<String>, bool) {
    match endpoint {
        Some(e) => (e.platforms().map(str::to_owned).collect(), !allow_direct),
        None => (BTreeSet::new(), false),
    }
}
pub fn http_error(status: u16) -> &'static str {
    match status {
        401 => "relay_not_authorized",
        403 => "platform_not_provisioned",
        409 => "instance_not_bound",
        408 | 429 | 500..=599 => "connector_unavailable",
        _ => "connector_refused",
    }
}
pub fn link_status(endpoint: &Endpoint, listing: &Value) -> Value {
    let mut platforms = Vec::new();
    for p in endpoint.platforms() {
        let accounts: Vec<_> = listing["statuses"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|row| row["platform"] == p)
            .flat_map(|row| row["accounts"].as_array().into_iter().flatten())
            .filter_map(|a| {
                let id = a["platformUserId"]
                    .as_str()
                    .or_else(|| a["platform_user_id"].as_str())?
                    .trim();
                (!id.is_empty()).then(|| json!({"platformUserId":id}))
            })
            .collect();
        platforms.push(json!({"platform":p,"accounts":accounts}));
    }
    json!({"ok":true,"platforms":platforms})
}
pub fn relay_link_verb(endpoint: Option<&Endpoint>, params: &Value, listing: &Value) -> Value {
    let Some(e) = endpoint else {
        return json!({"ok":false,"error":"relay_not_configured"});
    };
    match params["action"].as_str() {
        Some("status") => link_status(e, listing),
        Some("request" | "state" | "unlink") => {
            json!({"ok":false,"error":"account_management_disabled"})
        }
        _ => json!({"ok":false,"error":"unknown_action"}),
    }
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[
        Input::new(
            "GATEWAY_RELAY_ALLOW_DIRECT_PLATFORMS",
            InputType::Text,
            None,
        ),
        Input::new("GATEWAY_RELAY_URL", InputType::Text, None),
    ]
};
