//! Typed failures from provider adapters.
use serde_json::Value;
use std::fmt;

macro_rules! message_error {
    ($name:ident) => {
        #[derive(Debug, Clone, PartialEq, Eq)]
        pub struct $name(pub String);
        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }
        impl std::error::Error for $name {}
    };
}

message_error!(EmptyStreamError);
message_error!(RedirectRefusedError);
message_error!(MoAPresetNotFoundError);

#[derive(Debug, Clone, PartialEq)]
pub struct InvalidProviderResponseError {
    pub message: String,
    pub provider_error: Option<Value>,
}
impl fmt::Display for InvalidProviderResponseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for InvalidProviderResponseError {}

crate::native::failure::named! {
    @ EmptyStreamError: ["RuntimeError", "Exception"],
    @ RedirectRefusedError: ["Exception"],
    @ MoAPresetNotFoundError: ["ValueError", "Exception"],
    @ InvalidProviderResponseError: ["RuntimeError", "Exception"],
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::failure::NamedFailure;

    #[test]
    fn classes_keep_their_python_bases() {
        assert!(EmptyStreamError::KIND.is_a("RuntimeError"));
        assert!(RedirectRefusedError::KIND.is_a("Exception"));
        assert!(!RedirectRefusedError::KIND.is_a("RuntimeError"));
        assert!(MoAPresetNotFoundError::KIND.is_a("ValueError"));
        assert!(InvalidProviderResponseError::KIND.is_a("RuntimeError"));
        let err = InvalidProviderResponseError {
            message: "no choices".into(),
            provider_error: Some(serde_json::json!({"code": 1})),
        };
        assert_eq!(err.to_string(), "no choices");
        assert_eq!(EmptyStreamError("closed".into()).to_string(), "closed");
    }
}
