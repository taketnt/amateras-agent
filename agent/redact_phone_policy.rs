use serde_json::Value;
pub fn chat_keeps_phone_numbers(config: &Value) -> bool {
    config["security"]["redact_phone_numbers"] == false
}
pub fn mask(text: &str) -> String {
    use std::sync::LazyLock;
    static PHONE: LazyLock<regex_lite::Regex> = LazyLock::new(|| {
        regex_lite::Regex::new(r"\+[1-9][0-9 ()-]{6,24}[0-9]").expect("phone pattern")
    });
    PHONE
        .replace_all(text, |c: &regex_lite::Captures<'_>| {
            let s = &c[0];
            if (8..=15).contains(&s.bytes().filter(u8::is_ascii_digit).count()) {
                "***".to_string()
            } else {
                s.to_string()
            }
        })
        .into_owned()
}

/// A host-owned policy for visible assistant text. Never derive these
/// settings from a model response or from fields in a saved conversation.
#[derive(Default)]
pub struct ReplyPolicy {
    filter: Option<super::redact::Policy>,
    disabled: bool,
}
impl ReplyPolicy {
    pub fn new(
        config: &Value,
        vault: &super::redact_vault_values::Vault,
        sources: &Value,
    ) -> Result<Self, &'static str> {
        Ok(Self {
            filter: Some(super::redact::Policy::new(config, vault, sources)?),
            disabled: config["security"]["redact_secrets"] == false,
        })
    }

    pub fn redact_assistant_reply(&self, text: &str) -> String {
        if self.disabled {
            return text.to_owned();
        }
        self.redact_for_chat_egress(text)
    }

    pub fn redact_for_chat_egress(&self, text: &str) -> String {
        use super::redact::{Policy, UNVERIFIED};
        static DEFAULT: std::sync::LazyLock<Result<Policy, &'static str>> =
            std::sync::LazyLock::new(|| {
                Policy::new(&Value::Null, &Default::default(), &Value::Null)
            });
        let Some(filter) = self.filter.as_ref().or_else(|| DEFAULT.as_ref().ok()) else {
            return UNVERIFIED.into();
        };
        filter.reply_text(text)
    }

    pub(crate) fn visible(&self, text: &str) -> String {
        self.redact_assistant_reply(super::think_scrubber::strip_think_blocks(text).trim())
    }

    pub(crate) fn scrub_message(&self, row: &mut Value) {
        if let Some(s) = row["content"].as_str() {
            row["content"] = self.visible(s).into();
        }
    }
}
