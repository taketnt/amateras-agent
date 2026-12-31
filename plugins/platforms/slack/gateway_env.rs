//! Local Slack configuration. No client is created here.
pub const ALLOWED_USERS_ENV: &str = "SLACK_ALLOWED_USERS";
pub const ALLOW_ALL_ENV: &str = "SLACK_ALLOW_ALL_USERS";
pub const ALLOW_BOTS_ENV: &str = "SLACK_ALLOW_BOTS";
pub const ALLOWLIST_SUPPRESSES_PAIRING: bool = true;

#[derive(Default, Debug, PartialEq, Eq)]
pub struct HomeChannel {
    pub chat_id: String,
    pub name: String,
    pub thread_id: Option<String>,
    pub user_id: Option<String>,
    pub scope_id: Option<String>,
}

#[derive(Default)]
pub struct SlackConfig {
    pub enabled: bool,
    pub token: Option<String>,
    pub home: Option<HomeChannel>,
}
impl SlackConfig {
    pub fn apply_env(&mut self, get: impl Fn(&str) -> Option<String>) {
        let read = |key: &str| get(key).filter(|s| !s.is_empty());
        if let Some(token) = read("SLACK_BOT_TOKEN") {
            self.token = Some(token);
            self.enabled = true;
        }
        if let Some(chat_id) = read("SLACK_HOME_CHANNEL") {
            let prev = self
                .home
                .take()
                .filter(|v| v.chat_id == chat_id)
                .unwrap_or_default();
            self.home = Some(HomeChannel {
                chat_id,
                name: read("SLACK_HOME_CHANNEL_NAME").unwrap_or_default(),
                thread_id: read("SLACK_HOME_CHANNEL_THREAD_ID"),
                user_id: prev.user_id,
                scope_id: prev.scope_id,
            })
        }
    }
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[
        Input::new("SLACK_HOME_CHANNEL", InputType::Text, None),
        Input::new("SLACK_HOME_CHANNEL_NAME", InputType::Text, None),
        Input::new("SLACK_HOME_CHANNEL_THREAD_ID", InputType::Text, None),
    ]
};
