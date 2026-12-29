//! Platform metadata for registration without creating a Web API or Socket Mode client.
use super::{adapter_hint::PLATFORM_HINT, dashboard_card::dashboard_card, gateway_env};
use serde_json::{json, Value};

pub fn register() -> Value {
    let mut entry = json!({
        "name":"slack", "label":"Slack", "emoji":"💼", "allow_update_command":true,
        "required_env":["SLACK_BOT_TOKEN","SLACK_APP_TOKEN"],
        "cron_deliver_env_var":"SLACK_HOME_CHANNEL", "max_message_length":39000,
        "platform_hint":PLATFORM_HINT, "display_tier":"medium",
        "display_overrides":{"tool_progress":"off","long_running_notifications":false,"busy_ack_detail":false},
        "allowed_users_env":gateway_env::ALLOWED_USERS_ENV,
        "allow_all_env":gateway_env::ALLOW_ALL_ENV,
        "allow_bots_env":gateway_env::ALLOW_BOTS_ENV,
        "allowlist_suppresses_pairing":gateway_env::ALLOWLIST_SUPPRESSES_PAIRING
    });
    if let (Some(dest), Value::Object(card)) = (entry.as_object_mut(), dashboard_card()) {
        dest.extend(card);
    }
    entry
}
