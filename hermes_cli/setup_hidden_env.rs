//! Presentation only. Required fields and user allowlists stay visible.
pub const SETUP_HIDDEN_ENV_SUFFIXES: &[&str] = &[
    "_HOME_CHANNEL",
    "_HOME_CHANNEL_NAME",
    "_HOME_CHANNEL_THREAD_ID",
    "_HOME_ADDRESS",
    "_ALLOW_ALL_USERS",
    "_REPLY_TO_MODE",
    "_REPLY_MODE",
    "_REQUIRE_MENTION",
    "_AUTO_THREAD",
    "_FREE_RESPONSE_CHANNELS",
    "_FREE_RESPONSE_ROOMS",
    "_ALLOWED_CHANNELS",
    "_PROXY",
];

pub fn is_setup_hidden_env(name: &str) -> bool {
    SETUP_HIDDEN_ENV_SUFFIXES
        .iter()
        .any(|suffix| name.ends_with(*suffix))
}

pub fn show_in_setup(name: &str, required: bool) -> bool {
    required || !is_setup_hidden_env(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn required_fields_override_suffix_hiding() {
        for suffix in SETUP_HIDDEN_ENV_SUFFIXES {
            let name = format!("LINE{suffix}");
            assert!(!show_in_setup(&name, false));
            assert!(show_in_setup(&name, true));
        }
        assert!(show_in_setup("SLACK_ALLOWED_USERS", false));
        assert!(show_in_setup("SLACK_PROXY_URL", false));
        assert!(show_in_setup("line_proxy", false));
    }
}
