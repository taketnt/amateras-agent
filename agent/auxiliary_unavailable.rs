//! Diagnostics over non-secret credential status snapshots. No provider or login access.
use super::auxiliary_local_runtime::LLAMACPP_ALIASES;
use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuxiliaryClientUnavailable {
    ProviderCredentialsExhausted { provider: String, message: String },
    ProviderNotConfigured(String),
    Unavailable(String),
}

impl fmt::Display for AuxiliaryClientUnavailable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ProviderCredentialsExhausted { message, .. }
            | Self::ProviderNotConfigured(message)
            | Self::Unavailable(message) => f.write_str(message),
        }
    }
}
impl std::error::Error for AuxiliaryClientUnavailable {}

#[derive(Clone, Copy, Debug, Default)]
pub struct CredentialStatus {
    pub dead: bool,
    pub exhausted: bool,
    pub last_error_code: Option<u16>,
    pub exhausted_until: Option<f64>,
}

pub fn pool_cooldown_message(
    provider: &str,
    entries: &[CredentialStatus],
    now: f64,
    rate_limited_only: bool,
    format_local_reset: impl FnOnce(f64) -> String,
) -> Option<String> {
    if !now.is_finite() {
        return None;
    }
    let mut count = 0;
    let mut earliest = f64::INFINITY;
    for entry in entries.iter().filter(|e| !e.dead) {
        if rate_limited_only && entry.last_error_code != Some(429) {
            return None;
        }
        let until = entry
            .exhausted_until
            .filter(|t| t.is_finite() && *t > now)?;
        earliest = earliest.min(until);
        count += 1;
    }
    if count == 0 {
        return None;
    }
    let when = format_local_reset(earliest);
    let which = if count == 1 {
        "its only credential is".into()
    } else {
        format!("all {count} credentials are")
    };
    Some(format!("Provider '{provider}' is set in config.yaml but {which} cooling down. The next reset is at {when}. Wait for the reset, add another credential, or switch providers."))
}

pub fn no_provider_message_for_profile(profile: &str, home: &str) -> Option<String> {
    if profile.is_empty() || profile == "default" {
        return None;
    }
    Some(format!(
        "No provider is configured for profile '{profile}'. Check {}/config.yaml.",
        home.trim_end_matches('/')
    ))
}

pub enum ProviderAuth<'a> {
    ApiKey(&'a str),
    OAuth,
    Unknown,
    Other,
}

pub fn missing_provider_credentials_message(
    provider: &str,
    auth: ProviderAuth<'_>,
    cooldown: Option<String>,
) -> String {
    if let Some(message) = cooldown {
        return message;
    }
    let problem = if LLAMACPP_ALIASES.contains(&provider.trim().to_ascii_lowercase().as_str()) {
        "no local llama.cpp server is running. Start the local server".to_string()
    } else {
        match auth {
            ProviderAuth::ApiKey(variable) => {
                format!("no API key was found. Set the {variable} environment variable")
            }
            ProviderAuth::Unknown => format!(
                "no API key was found. Set the {}_API_KEY environment variable",
                provider.to_ascii_uppercase().replace('-', "_")
            ),
            ProviderAuth::OAuth => {
                "no credentials were found. Sign in to the configured provider".into()
            }
            ProviderAuth::Other => {
                "no credentials were found. Configure credentials locally".into()
            }
        }
    };
    format!("Provider '{provider}' is set in config.yaml but {problem}, or switch to a different provider.")
}

crate::native::failure::named! {
    @ AuxiliaryClientUnavailable: ["RuntimeError", "Exception"],
    ProviderNotConfiguredError: ["RuntimeError", "Exception"],
}

crate::native::inputs::required! {
    Marker {
        message,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Marker {
        code,
        message,
    }
}
