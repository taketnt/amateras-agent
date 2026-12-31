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
