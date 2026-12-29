//! Platform restrictions only. The caller still checks registration and authorization.
pub fn toolset_allowed_for_platform(ts_key: &str, _platform: &str) -> bool {
    !matches!(ts_key, "discord" | "discord_admin")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gateway::webhook_targets::BUILTIN_DELIVER_PLATFORMS;

    #[test]
    fn excluded_platform_toolsets_never_become_available() {
        for platform in BUILTIN_DELIVER_PLATFORMS
            .into_iter()
            .chain(["cli", "discord", "other"])
        {
            for key in ["discord", "discord_admin"] {
                assert!(!toolset_allowed_for_platform(key, platform));
            }
            assert!(toolset_allowed_for_platform("file", platform));
            assert!(toolset_allowed_for_platform("unregistered", platform));
        }
    }
}
