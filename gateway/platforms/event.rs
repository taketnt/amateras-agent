//! Adapter event state. Preserve the authenticated envelope when combining consecutive text.
pub use crate::gateway::platform_adapter::{MessageKind as MessageType, ProcessingOutcome};
use crate::gateway::{
    config::messaging,
    platform_adapter::{ChatType, Inbound},
    session_client::{client_problem, normalized_client},
};
use serde_json::Value;
use std::collections::HashMap;
pub fn clean_attachment_filename(name: &str) -> String {
    let base:String=name.rsplit(['/','\\']).next().unwrap_or_default().chars().filter(|c|!c.is_control()&&!matches!(*c,
      '\u{ad}'|'\u{600}'..='\u{605}'|'\u{61c}'|'\u{6dd}'|'\u{70f}'|'\u{180e}'|'\u{200b}'..='\u{200f}'|'\u{202a}'..='\u{202e}'|'\u{2060}'..='\u{206f}'|'\u{feff}'|'\u{fff9}'..='\u{fffb}'|'\u{e0000}'..='\u{e007f}')).collect();
    let base = base.trim();
    if matches!(base, "" | "." | "..") {
        return String::new();
    }
    if base.chars().count() <= 255 {
        return base.into();
    }
    let suffix = base
        .rsplit_once('.')
        .filter(|(s, e)| !s.is_empty() && e.chars().count() <= 16)
        .map(|(_, e)| format!(".{e}"))
        .unwrap_or_default();
    base.chars()
        .take(255 - suffix.chars().count())
        .collect::<String>()
        + &suffix
}
pub fn command_text(input: &str) -> &str {
    let mut text = input.trim_start();
    loop {
        let (line, next) = text.split_once('\n').unwrap_or((text, ""));
        let Some((kind, value)) = line.split_once(':') else {
            break;
        };
        if value.is_empty()
            || !matches!(
                kind.to_ascii_lowercase().as_str(),
                "@image" | "@file" | "@url"
            )
        {
            break;
        }
        text = next;
    }
    text.trim_start()
}
pub fn command_name(input: &str) -> Option<String> {
    let raw = command_text(input)
        .strip_prefix('/')?
        .split_whitespace()
        .next()?
        .split('@')
        .next()?;
    (!raw.contains('/') && !raw.is_empty()).then(|| raw.to_lowercase())
}
#[derive(Clone)]
pub struct MessageEvent {
    pub platform: String,
    pub inbound: Inbound,
    pub reply_author_name: Option<String>,
    pub media_filenames: Vec<String>,
    pub voice_consult: bool,
    pub voice_text_mirror: bool,
    pub pending_stt: Option<Value>,
    pub interrupt_accepted: bool,
    origin: Option<String>,
    client: Option<Value>,
}
impl MessageEvent {
    pub fn new(platform: &str, inbound: Inbound) -> Result<Self, &'static str> {
        if !messaging(platform) {
            return Err("unsupported event platform");
        }
        Ok(Self {
            platform: platform.into(),
            inbound,
            reply_author_name: None,
            media_filenames: vec![],
            voice_consult: false,
            voice_text_mirror: false,
            pending_stt: None,
            interrupt_accepted: false,
            origin: None,
            client: None,
        })
    }
    pub fn set_turn_origin(&mut self, value: &str) {
        self.origin = matches!(
            value,
            "process_notification" | "delegation_result" | "kanban_wake"
        )
        .then(|| value.to_owned());
    }
    pub fn turn_origin(&self) -> Option<&str> {
        self.origin.as_deref()
    }
    pub fn clear_turn_origin(&mut self) {
        self.origin = None
    }
    pub fn set_turn_client(&mut self, value: &Value) {
        if client_problem(value).is_none() {
            self.client = normalized_client(value).ok()
        }
    }
    pub fn turn_client(&self) -> Option<&Value> {
        self.client.as_ref()
    }
    pub fn accept_interrupt(&mut self) {
        self.interrupt_accepted = true
    }
    pub fn forget_pending_stt(&mut self) {
        self.pending_stt = None
    }
    fn sender(&self) -> Option<(bool, &str)> {
        let i = &self.inbound;
        let sender = i
            .user_id_alt
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or(&i.user_id);
        if !sender.is_empty() {
            Some((false, sender))
        } else if i.chat_type == ChatType::Dm && !i.chat_id.is_empty() {
            Some((true, &i.chat_id))
        } else {
            None
        }
    }
    pub fn same_burst_sender(&self, other: &Self) -> bool {
        self.platform == other.platform
            && self.sender().is_some()
            && self.sender() == other.sender()
    }
    pub fn reply_context_conflicts(&self, other: &Self) -> bool {
        let (a, b) = (&self.inbound, &other.inbound);
        a.reply_to_text.as_ref().is_some_and(|s| !s.is_empty())
            && b.reply_to_text.as_ref().is_some_and(|s| !s.is_empty())
            && (a.reply_to != b.reply_to
                || a.reply_to_text != b.reply_to_text
                || a.reply_to_author_id != b.reply_to_author_id
                || self.reply_author_name != other.reply_author_name
                || a.is_own_message != b.is_own_message)
    }
    fn absorb_flags(&mut self, other: &Self) {
        let (a, b) = (&mut self.inbound, &other.inbound);
        if a.reply_expected != Some(true) && b.reply_expected != Some(false) {
            a.reply_expected = b.reply_expected
        }
        a.allow_gateway_control = Some(
            a.allow_gateway_control.unwrap_or(true) && b.allow_gateway_control.unwrap_or(true),
        );
    }
    pub fn absorb_debounced_text(&mut self, other: &Self) -> bool {
        if !self.same_burst_sender(other)
            || self.reply_context_conflicts(other)
            || self.inbound.chat_id != other.inbound.chat_id
            || self.inbound.thread_id != other.inbound.thread_id
            || self.inbound.acl_chat_id != other.inbound.acl_chat_id
        {
            return false;
        }
        self.absorb_flags(other);
        let (a, b) = (&mut self.inbound, &other.inbound);
        if !b.text.is_empty() {
            if !a.text.is_empty() {
                a.text.push('\n')
            }
            a.text.push_str(&b.text)
        }
        if a.reply_to_text.as_ref().is_none_or(String::is_empty)
            && b.reply_to_text.as_ref().is_some_and(|s| !s.is_empty())
        {
            a.reply_to = b.reply_to.clone();
            a.reply_to_text = b.reply_to_text.clone();
            a.reply_to_author_id = b.reply_to_author_id.clone();
            a.is_own_message = b.is_own_message;
            self.reply_author_name = other.reply_author_name.clone();
        }
        if b.message_id.is_some() {
            a.message_id = b.message_id.clone()
        }
        true
    }
    pub fn absorb_turn_input(&mut self, other: &Self) {
        self.absorb_flags(other);
        if self.inbound.user_id != other.inbound.user_id {
            self.inbound.user_id.clear();
            self.inbound.user_name = None;
            self.inbound.user_id_alt = None;
        }
        if self.voice_consult != other.voice_consult {
            self.voice_consult = true;
            self.voice_text_mirror = true
        }
        self.voice_text_mirror |= other.voice_text_mirror;
    }
    pub fn extend_media(&mut self, other: &Self) {
        if !self.media_filenames.is_empty() || !other.media_filenames.is_empty() {
            self.media_filenames
                .resize(self.inbound.media.len(), String::new());
            self.media_filenames
                .extend((0..other.inbound.media.len()).map(|i| {
                    other
                        .media_filenames
                        .get(i)
                        .map(|s| clean_attachment_filename(s))
                        .unwrap_or_default()
                }));
        }
        self.inbound.media.extend_from_slice(&other.inbound.media)
    }
    pub fn is_command(&self) -> bool {
        self.inbound.allow_gateway_control.unwrap_or(true)
            && command_text(&self.inbound.text).starts_with('/')
    }
    pub fn get_command(&self) -> Option<String> {
        if self.is_command() {
            command_name(&self.inbound.text)
        } else {
            None
        }
    }
    pub fn replace_command(&mut self, prompt: &str) {
        let input = self.inbound.text.trim_start();
        self.inbound.text = input[..input.len() - command_text(input).len()].to_owned() + prompt;
    }
    pub fn get_command_args(&self) -> String {
        if !self.is_command() {
            return self.inbound.text.clone();
        }
        command_text(&self.inbound.text)
            .split_once(char::is_whitespace)
            .map(|(_, s)| s.trim_start())
            .unwrap_or("")
            .replace("——", "--")
            .replace('—', "--")
            .replace('–', "-")
    }
}
pub type TextBatchKey = (String, Option<String>);
pub fn shared_sender_suffix(event: &MessageEvent) -> String {
    if event.inbound.user_id.is_empty() {
        String::new()
    } else {
        format!(":from:{}", event.inbound.user_id)
    }
}
pub fn text_batch_slot(
    pending: &HashMap<TextBatchKey, MessageEvent>,
    key: &str,
    event: &MessageEvent,
) -> TextBatchKey {
    let primary = (key.to_owned(), None);
    let alt = (key.to_owned(), Some(shared_sender_suffix(event)));
    if pending.contains_key(&alt)
        || pending
            .get(&primary)
            .is_some_and(|held| shared_sender_suffix(held) != shared_sender_suffix(event))
    {
        alt
    } else {
        primary
    }
}

crate::native::patterns::compiled!(
    ATTACHMENT_REF_PATTERN,
    r#"(?i)^(?:@(?:image|file|url):[^\n]+\n?)+"#
);

pub const MAX_FILENAME_CHARS: usize = 255;
