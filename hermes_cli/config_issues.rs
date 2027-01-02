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
    dataclass(frozen = false, keyword_only = false)
    ConfigIssue {
        severity,
        message,
        hint,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn issues_append_in_order() {
        let mut issues = Vec::new();
        issue(&mut issues, "error", "bad", "fix it");
        issue(&mut issues, "warning", "odd", "");
        assert_eq!(
            issues,
            [
                ConfigIssue {
                    severity: "error".into(),
                    message: "bad".into(),
                    hint: "fix it".into()
                },
                ConfigIssue {
                    severity: "warning".into(),
                    message: "odd".into(),
                    hint: String::new()
                },
            ]
        );
    }
}
