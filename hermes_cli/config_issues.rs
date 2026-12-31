#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfigIssue {
    pub severity: String,
    pub message: String,
    pub hint: String,
}

pub fn issue(issues: &mut Vec<ConfigIssue>, severity: &str, message: &str, hint: &str) {
    issues.push(ConfigIssue {
        severity: severity.into(),
        message: message.into(),
        hint: hint.into(),
    });
}

crate::native::records::snapshot! {
    ConfigIssue {
        severity,
        message,
        hint,
    }
}
