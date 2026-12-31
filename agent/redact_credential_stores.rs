use regex_lite::Regex;
use std::sync::LazyLock;
pub fn mask(line: &str) -> String {
    static STORE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?i)(?:^|[ \t])(?:machine\s+\S+\s+login|default\s+login|credential_process\s*=|aws_(?:secret_access_key|session_token)\s*=|(?:password|passwd)\s+\S+)|(?:^|/):?_authToken\s*=|^\s*[^:\s]+:[0-9*]+:[^:\s]+:[^:\s]+:"#).expect("credential store")
    });
    if STORE.is_match(line) {
        "***".into()
    } else {
        line.into()
    }
}

pub fn matches_netrc_keywords(value: &str) -> bool {
    matches!(value, "machine" | "login" | "password" | "account" | "port")
}
