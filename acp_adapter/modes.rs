pub const DEFAULT_MODE: &str = "default";
pub const DEFAULT_EDIT_APPROVAL_POLICY: &str = "ask";
pub const EDIT_APPROVAL_POLICY_CONFIG_ID: &str = "edit_approval_policy";
pub const MODES: [(&str, &str, &str, &str); 3] = [
    ("default", "ask", "Default", "Ask before edits."),
    (
        "accept_edits",
        "workspace_session",
        "Accept Edits",
        "Allow workspace and temporary edits except sensitive paths.",
    ),
    (
        "dont_ask",
        "session",
        "Don't Ask",
        "Allow edits for this session except sensitive paths.",
    ),
];
pub fn mode_to_edit_approval_policy(mode: &str) -> Option<&'static str> {
    MODES.iter().find(|row| row.0 == mode).map(|row| row.1)
}
pub fn edit_approval_policy_to_mode(policy: &str) -> Option<&'static str> {
    MODES.iter().find(|row| row.1 == policy).map(|row| row.0)
}
