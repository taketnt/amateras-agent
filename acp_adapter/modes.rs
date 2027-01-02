pub const DEFAULT_MODE: &str = "default";
pub const DEFAULT_EDIT_APPROVAL_POLICY: &str = "ask";
pub const EDIT_APPROVAL_POLICY_CONFIG_ID: &str = "edit_approval_policy";
pub const MODES: [(&str, &str, &str, &str); 3] = [
    ("default", "ask", "Default", "Ask before edits."),
    (
        "accept_edits",
        "workspace_session",
        "Accept Edits",
        "Auto-allow workspace and temp-dir edits; still asks for sensitive paths.",
    ),
    (
        "dont_ask",
        "session",
        "Don't Ask",
        "Auto-allow file edits for this session except sensitive paths.",
    ),
];
pub fn mode_to_edit_approval_policy(mode: &str) -> Option<&'static str> {
    MODES.iter().find(|row| row.0 == mode).map(|row| row.1)
}
pub fn edit_approval_policy_to_mode(policy: &str) -> Option<&'static str> {
    MODES.iter().find(|row| row.1 == policy).map(|row| row.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modes_and_policies_map_both_ways() {
        for (mode, policy, _, _) in MODES {
            assert_eq!(mode_to_edit_approval_policy(mode), Some(policy));
            assert_eq!(edit_approval_policy_to_mode(policy), Some(mode));
        }
        assert_eq!(
            mode_to_edit_approval_policy(DEFAULT_MODE),
            Some(DEFAULT_EDIT_APPROVAL_POLICY)
        );
        assert_eq!(mode_to_edit_approval_policy("other"), None);
        assert_eq!(
            MODES[1].3,
            "Auto-allow workspace and temp-dir edits; still asks for sensitive paths."
        );
    }
}
