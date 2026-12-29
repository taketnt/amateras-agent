use serde_json::{json, Value};

pub const DASHBOARD_ENV_VARS: [&str; 3] =
    ["SLACK_BOT_TOKEN", "SLACK_APP_TOKEN", "SLACK_ALLOWED_USERS"];

fn member_id(id: &str) -> bool {
    id == "*"
        || (id.len() >= 3
            && id.starts_with(['U', 'W'])
            && id
                .bytes()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit()))
}

/// Return a fixed message only. Never echo the value supplied by the dashboard.
pub fn validate_env_value(name: &str, value: &str) -> Result<(), &'static str> {
    match name {
        "SLACK_BOT_TOKEN" if !value.starts_with("xoxb-") =>
            Err("Slack Bot Token must start with xoxb-. Paste the bot token from OAuth & Permissions."),
        "SLACK_APP_TOKEN" if !value.starts_with("xapp-") =>
            Err("Slack App Token must start with xapp-. Paste the app-level token from Basic Information > App-Level Tokens."),
        "SLACK_ALLOWED_USERS" if !value.split(',').map(str::trim).filter(|s| !s.is_empty()).all(member_id) =>
            Err("Slack allowed user IDs must be comma-separated member IDs like U01ABC2DEF3."),
        _ => Ok(()),
    }
}

pub fn dashboard_card() -> Value {
    json!({
        "dashboard_description":"Use Amateras from Slack via Socket Mode. Add allowed Slack member IDs so connected bots can respond.",
        "docs_url":"https://api.slack.com/apps",
        "dashboard_env_vars":DASHBOARD_ENV_VARS
    })
}
