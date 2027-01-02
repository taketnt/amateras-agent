//! Fail closed for diagnostic text and structured exports. No credential files are read.
use super::{
    redact_vault_values::Vault,
    redaction::{
        exact_stream::ExactValueStreamScrubber, field_dumps::redact_labelled_fields_strict,
        prefix_matcher::mask_prefixes,
    },
};
use serde_json::Value;
pub const UNVERIFIED: &str = "[redaction-unverified]";
fn opaque(text: &str) -> String {
    let mut out = String::new();
    let mut start = 0;
    for (i, c) in text
        .char_indices()
        .chain(std::iter::once((text.len(), '\0')))
    {
        if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
            continue;
        }
        let raw = &text[start..i];
        let word = raw.trim_end_matches('.');
        if super::redact_discord::matches(word) || super::redact_zhipu::matches(word) {
            out.push_str("***");
            out.push_str(&raw[word.len()..])
        } else {
            out.push_str(raw)
        }
        if i < text.len() {
            out.push(c);
            start = i + c.len_utf8()
        }
    }
    out
}
fn line(text: &str) -> String {
    let s = super::redact_headers::mask(text);
    let s = super::redact_credential_stores::mask(&s);
    let s = super::redact_db_url::mask(&s);
    let s = super::redact_connstr::mask(&s);
    let s = super::redact_spaced_cfg::mask(&s);
    mask_prefixes(&opaque(&s), &[]).unwrap_or_else(|_| UNVERIFIED.into())
}
pub fn diagnostic(text: &str) -> String {
    if text.len() > 8 << 20 {
        return UNVERIFIED.into();
    }
    let text = super::redact_partial_keys::mask(text);
    let Ok(text) = redact_labelled_fields_strict(&text) else {
        return UNVERIFIED.into();
    };
    let mut result = String::new();
    for part in text.split_inclusive('\n') {
        let raw = part.strip_suffix('\n').unwrap_or(part);
        result.push_str(&super::redact_control_split::protect(raw, line));
        if part.ends_with('\n') {
            result.push('\n')
        }
    }
    result
}
pub struct Policy {
    exact: ExactValueStreamScrubber,
    keep_phones: bool,
    patterns: Vec<regex_lite::Regex>,
}
impl Policy {
    pub fn new(config: &Value, vault: &Vault, sources: &Value) -> Result<Self, &'static str> {
        let exact = ExactValueStreamScrubber::new(
            &vault.values(),
            &super::redact_secret_sources::exact_forms(sources),
        )?;
        Ok(Self {
            exact,
            keep_phones: super::redact_phone_policy::chat_keeps_phone_numbers(config),
            patterns: vec![],
        })
    }
    pub fn add_pattern(&mut self, pattern: &str) -> Result<(), &'static str> {
        if self.patterns.len() >= 64
            || pattern.is_empty()
            || pattern.len() > 2048
            || super::redact_pattern_shape::structure(pattern).is_none()
        {
            return Err("invalid masking expression");
        }
        let compiled = regex_lite::Regex::new(pattern).map_err(|_| "invalid masking expression")?;
        if compiled.is_match("") {
            return Err("empty masking expression");
        }
        self.patterns.push(compiled);
        Ok(())
    }
    /// Scan through invisible separators without changing the spelling
    /// of clean replies (notably emoji sequences joined by U+200D).
    pub(super) fn reply_text(&self, raw: &str) -> String {
        if raw.len() > 8 << 20 {
            return UNVERIFIED.into();
        }
        let Ok(checked) = self.exact.redact_exact_values(raw) else {
            return UNVERIFIED.into();
        };
        let shadow = super::redact_control_split::strip_shadow(&checked);
        let masked = self.mask_shadow(&shadow);
        if masked == shadow {
            checked
        } else {
            masked
        }
    }

    pub fn text(&self, raw: &str) -> String {
        if raw.len() > 8 << 20 {
            return UNVERIFIED.into();
        }
        let shadow = super::redact_control_split::strip_shadow(raw);
        self.mask_shadow(&shadow)
    }
    fn mask_shadow(&self, shadow: &str) -> String {
        let Ok(safe) = self.exact.redact_exact_values(shadow) else {
            return UNVERIFIED.into();
        };
        let mut text = diagnostic(&safe);
        for pattern in &self.patterns {
            text = pattern.replace_all(&text, "***").into_owned()
        }
        if self.keep_phones {
            text
        } else {
            super::redact_phone_policy::mask(&text)
        }
    }
    pub fn value(&self, value: &Value) -> Value {
        super::redact_structured::walk(value, &|s| self.text(s))
    }
    pub fn command(&self, raw: &str) -> String {
        let rendered = super::redact_approval_display::sanitize_command_for_display(raw, false);
        let safe = self.text(raw);
        if safe != raw && safe != super::redact_control_split::strip_shadow(raw) {
            return super::redact_approval_display::sanitize_command_for_display(&safe, false);
        }
        rendered
    }
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new("AMATERAS_REDACT_SECRETS", InputType::Flag, None)]
};

pub fn matches_key_secret_qualifiers(value: &str) -> bool {
    matches!(
        value,
        "secret"
            | "private"
            | "signing"
            | "encryption"
            | "encrypt"
            | "master"
            | "hmac"
            | "symmetric"
            | "access"
    )
}

pub const ORDERED_HOME_PREFIXES: &[&str] = &["$HOME/", "${HOME}/"];

pub fn matches_shell_rc_basenames(value: &str) -> bool {
    matches!(
        value,
        ".bashrc"
            | ".bash_profile"
            | ".bash_login"
            | ".profile"
            | ".zshrc"
            | ".zprofile"
            | ".zlogin"
            | ".zshenv"
    )
}

pub fn suffix_python_repr_credential_suffixes(value: &str) -> bool {
    [
        "apikey",
        "api_key",
        "token",
        "secret",
        "password",
        "passwd",
        "credential",
        "credentials",
    ]
    .iter()
    .any(|part| value.ends_with(part))
}

pub fn matches_python_repr_secret_keys(value: &str) -> bool {
    matches!(
        value,
        "access_token"
            | "refresh_token"
            | "id_token"
            | "auth_token"
            | "token"
            | "api_key"
            | "apikey"
            | "client_secret"
            | "secret"
            | "password"
            | "passwd"
            | "private_key"
            | "credential"
            | "credentials"
            | "authorization"
            | "bearer"
            | "secret_value"
            | "raw_secret"
            | "secret_input"
            | "key_material"
    )
}

pub fn matches_env_dump_commands(value: &str) -> bool {
    matches!(value, "env" | "printenv" | "set" | "export" | "declare")
}

pub fn suffix_python_repr_env_suffixes(value: &str) -> bool {
    [
        "_API_KEY",
        "_TOKEN",
        "_SECRET",
        "_PASSWORD",
        "_PASSWD",
        "_CREDENTIAL",
        "_CREDENTIALS",
    ]
    .iter()
    .any(|part| value.ends_with(part))
}

pub fn matches_hash_algo_names(value: &str) -> bool {
    matches!(
        value,
        "md5"
            | "sha1"
            | "sha224"
            | "sha256"
            | "sha384"
            | "sha512"
            | "sha3-224"
            | "sha3-256"
            | "sha3-384"
            | "sha3-512"
            | "blake2b"
            | "blake2s"
            | "ripemd160"
            | "crc32"
            | "crc32c"
    )
}

pub fn matches_pattern_first_commands(value: &str) -> bool {
    matches!(value, "grep" | "awk" | "sed")
}

pub fn matches_config_literal_values(value: &str) -> bool {
    matches!(
        value,
        "true" | "false" | "yes" | "no" | "on" | "off" | "null" | "none"
    )
}

pub fn matches_sensitive_query_params(value: &str) -> bool {
    matches!(
        value,
        "access_token"
            | "refresh_token"
            | "id_token"
            | "token"
            | "api_key"
            | "apikey"
            | "client_secret"
            | "password"
            | "auth"
            | "jwt"
            | "session"
            | "secret"
            | "key"
            | "code"
            | "signature"
            | "x-amz-signature"
            | "x-goog-signature"
            | "sig"
            | "usertoken"
    )
}

pub fn matches_file_read_commands(value: &str) -> bool {
    matches!(
        value,
        "cat"
            | "head"
            | "tail"
            | "type"
            | "bat"
            | "less"
            | "more"
            | "nl"
            | "zcat"
            | "tac"
            | "view"
            | "batcat"
            | "grep"
            | "awk"
            | "sed"
            | "get-content"
            | "gc"
    )
}

pub const REDACT_WALK_MAX_DEPTH: usize = 320;

crate::native::inputs::selectors! {
    @module membership;
    Text {
        ey_j ["eyJ"],
        ls0t_ls1_crud_jti ["LS0tLS1CRUdJTi"],
    }
}

/// History suggestions are shared between conversations. Check shapes only:
/// no vault lookup, no logging preferences and no phone-number masking.
pub fn carries_credential(text: &str) -> bool {
    if text.len() > 8 << 20 {
        return true;
    }
    fn suspect(raw: &str) -> bool {
        if diagnostic(raw) != raw {
            return true;
        }
        // Also cover query parameters not used by the database URL masker.
        raw.split(['?', '&', ';', '#']).skip(1).any(|field| {
            let Some((key, value)) = field.split_once('=') else {
                return false;
            };
            if key.len() > 128 || value.trim().is_empty() {
                return false;
            }
            let mut name = String::new();
            let mut bytes = key.bytes();
            while let Some(b) = bytes.next() {
                if b == b'%' {
                    let Some(h) = bytes.next().and_then(|n| (n as char).to_digit(16)) else {
                        return false;
                    };
                    let Some(l) = bytes.next().and_then(|n| (n as char).to_digit(16)) else {
                        return false;
                    };
                    name.push((h * 16 + l) as u8 as char);
                } else {
                    name.push(b as char);
                }
            }
            matches_sensitive_query_params(&name.to_ascii_lowercase())
        })
    }
    if suspect(text) {
        return true;
    }
    let shadow = super::redact_control_split::strip_shadow(text);
    if shadow != text && suspect(&shadow) {
        return true;
    }
    if shadow.contains(['\n', '\t', '\r']) {
        // A wrapped token and a label separated from its value by a line
        // break must be checked both joined and separated by whitespace.
        let joined = shadow.replace(['\n', '\t', '\r'], "");
        return suspect(&joined) || suspect(&shadow.replace(['\n', '\t', '\r'], " "));
    }
    false
}
