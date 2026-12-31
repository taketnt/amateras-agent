use serde_json::Value;
pub fn adopt_external_logins_enabled(config: &Value) -> bool {
    config["auth"]["adopt_external_logins"] != false
}
pub fn cli_login_served_by<'a>(profiles: &'a [Value], source: &str) -> Option<&'a str> {
    profiles
        .iter()
        .filter(|p| p["provider_source"] == "user")
        .find(|p| {
            p["serves_cli_logins"]
                .as_array()
                .is_some_and(|v| v.iter().any(|s| s == source))
        })
        .and_then(|p| {
            p["display_name"]
                .as_str()
                .filter(|s| !s.trim().is_empty())
                .or_else(|| p["name"].as_str())
        })
}
pub fn may_adopt(config: &Value, profiles: &[Value], source: &str) -> bool {
    adopt_external_logins_enabled(config) && cli_login_served_by(profiles, source).is_none()
}

crate::native::records::record! {
    pub struct RemovalResult {
        cleaned: Vec<String> => [],
        hints: Vec<String> => [],
        suppress: bool => true,
    }
}
