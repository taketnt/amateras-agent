use std::collections::BTreeMap;
pub type Values = BTreeMap<String, String>;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorKind {
    NotConfigured,
    BinaryMissing,
    AuthFailed,
    AuthExpired,
    InvalidReference,
    Network,
    EmptyValue,
    Timeout,
    RateLimited,
    Other,
}
impl ErrorKind {
    pub fn temporary(self) -> bool {
        matches!(self, Self::Network | Self::Timeout | Self::RateLimited)
    }
}
pub fn valid_name(name: &str) -> bool {
    name.as_bytes()
        .first()
        .is_some_and(|c| c.is_ascii_alphabetic() || *c == b'_')
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}
pub fn classify(message: &str) -> ErrorKind {
    let s = message.to_ascii_lowercase();
    for (kind, words) in [
        (
            ErrorKind::AuthExpired,
            &["token expired", "session expired"][..],
        ),
        (
            ErrorKind::AuthFailed,
            &[
                "unauthorized",
                "invalid token",
                "forbidden",
                "permission denied",
            ],
        ),
        (
            ErrorKind::RateLimited,
            &["rate limit", "too many requests", "429"],
        ),
        (ErrorKind::Timeout, &["timed out", "timeout"]),
        (
            ErrorKind::Network,
            &[
                "connection refused",
                "unreachable",
                "connection reset",
                "dns error",
            ],
        ),
    ] {
        if words.iter().any(|w| s.contains(w)) {
            return kind;
        }
    }
    ErrorKind::Other
}

crate::hermes_cli::config::readers! {
    Cfg {
        enabled,
    }
}
