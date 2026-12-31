//! Fail closed for diagnostic text and structured exports. No credential files are read.
use super::{
    redact_vault_values::Vault,
    redaction::{
        exact_stream::ExactValueStreamScrubber, field_dumps::redact_labelled_fields,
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
    let Ok(text) = redact_labelled_fields(&text) else {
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
    pub fn text(&self, raw: &str) -> String {
        if raw.len() > 8 << 20 {
            return UNVERIFIED.into();
        }
        let shadow = super::redact_control_split::strip_shadow(raw);
        let Ok(safe) = self.exact.redact_exact_values(&shadow) else {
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
