//! Host transport contracts. Only public settings cross the adapter boundary.
use serde_json::{json, Value};
use std::collections::BTreeMap;
#[derive(Clone, PartialEq, Eq)]
pub struct HomeChat {
    pub chat_id: String,
    pub name: String,
    pub thread_id: Option<String>,
}
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum ReplyMode {
    Off,
    #[default]
    First,
    All,
}
#[derive(Clone)]
pub struct PlatformSettings {
    pub enabled: bool,
    pub home_channel: Option<HomeChat>,
    pub reply_to_mode: ReplyMode,
    pub typing_indicator: bool,
    pub typing_status_text: Option<String>,
    extra: Value,
}
impl PlatformSettings {
    pub fn extra(&self) -> &Value {
        &self.extra
    }
}
impl Default for PlatformSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            home_channel: None,
            reply_to_mode: ReplyMode::First,
            typing_indicator: true,
            typing_status_text: None,
            extra: json!({}),
        }
    }
}
pub fn platform_settings(config: &Value) -> PlatformSettings {
    let home = &config["home_channel"];
    let home_channel = home["chat_id"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .map(|id| HomeChat {
            chat_id: id.into(),
            name: home["name"].as_str().unwrap_or("Home").into(),
            thread_id: home["thread_id"].as_str().map(str::to_string),
        });
    let mut extra = json!({});
    for k in [
        "bot_users",
        "mention_patterns",
        "require_mention",
        "dm_policy",
        "group_policy",
        "allow_from",
        "group_allow_from",
        "allowed_users",
        "allowed_chats",
        "allow_bots",
        "port",
        "thread_replies",
        "channel_ids",
        "max_message_length",
    ] {
        let v = &config["extra"][k];
        if v.is_string()
            || v.is_boolean()
            || v.is_number()
            || v.as_array()
                .is_some_and(|a| a.iter().all(|x| x.is_string() || x.is_number()))
        {
            extra[k] = v.clone();
        }
    }
    PlatformSettings {
        enabled: config["enabled"] == true,
        home_channel,
        extra,
        reply_to_mode: match config["reply_to_mode"].as_str() {
            Some("off") => ReplyMode::Off,
            Some("all") => ReplyMode::All,
            _ => ReplyMode::First,
        },
        typing_indicator: config["typing_indicator"].as_bool().unwrap_or(true),
        typing_status_text: config["typing_status_text"].as_str().map(str::to_string),
    }
}
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum ChatType {
    #[default]
    Dm,
    Group,
    Channel,
    Forum,
}
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum MessageKind {
    #[default]
    Text,
    Command,
    Photo,
    Video,
    Voice,
    Audio,
    Document,
    Sticker,
    Location,
}
#[derive(Clone)]
pub struct Attachment {
    pub path: String,
    pub mime_type: String,
    pub text_inlined: Option<bool>,
}
#[derive(Default, Clone)]
pub struct Inbound {
    pub chat_id: String,
    pub user_id: String,
    pub text: String,
    pub message_id: Option<String>,
    pub thread_id: Option<String>,
    pub chat_type: ChatType,
    pub chat_name: Option<String>,
    pub user_name: Option<String>,
    pub is_bot: bool,
    pub reply_to: Option<String>,
    pub media: Vec<Attachment>,
    pub kind: MessageKind,
    pub user_id_alt: Option<String>,
    pub allow_gateway_control: Option<bool>,
    pub reply_expected: Option<bool>,
    pub channel_prompt: Option<String>,
    pub reply_to_text: Option<String>,
    pub reply_to_author_id: Option<String>,
    pub is_own_message: bool,
    pub acl_chat_id: Option<String>,
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum MediaKind {
    Image,
    ImageUrl,
    Voice,
    Video,
    Document,
    AnimationUrl,
}
#[derive(Clone)]
pub struct Media {
    pub kind: MediaKind,
    pub source: String,
    pub filename: Option<String>,
    pub is_voice: bool,
}
#[derive(Clone)]
pub struct ApprovalCard {
    pub session_key: String,
    pub request_id: Option<String>,
    pub actions: Vec<(String, String, String)>,
}
#[derive(Clone)]
pub struct ClarifyCard {
    pub session_key: String,
    pub clarify_id: String,
    pub choices: Vec<String>,
    pub multi_select: bool,
}
#[derive(Clone)]
pub enum Payload {
    Media(Media),
    Approval(ApprovalCard),
    Clarify(ClarifyCard),
}
#[derive(Default, Clone)]
pub struct Outbound {
    pub chat_id: String,
    pub text: String,
    pub reply_to: Option<String>,
    pub thread_id: Option<String>,
    pub payload: Option<Payload>,
    pub metadata: Option<Value>,
    pub origin: Option<String>,
    pub interim: bool,
    pub plain_text: bool,
    pub origin_session_id: Option<String>,
    pub delegated: bool,
}
#[derive(Clone)]
pub struct Receipt {
    pub success: bool,
    pub message_id: Option<String>,
    pub error: Option<String>,
    pub retry_after: Option<f64>,
    pub delivered_ids: Vec<String>,
    pub is_final: bool,
    pub uncertain: bool,
    pub never_sent: bool,
    pub link_fallback: bool,
    pub delivered_text: Option<String>,
    pub permanent: bool,
    pub resume_token: Option<String>,
}
impl Default for Receipt {
    fn default() -> Self {
        Self {
            success: false,
            message_id: None,
            error: None,
            retry_after: None,
            delivered_ids: vec![],
            is_final: true,
            uncertain: false,
            never_sent: false,
            link_fallback: false,
            delivered_text: None,
            permanent: false,
            resume_token: None,
        }
    }
}
pub struct ChatInfo {
    pub name: String,
    pub kind: ChatType,
}
pub enum ConnectionStatus {
    Connected,
    Retrying,
}
pub enum ProcessingOutcome {
    Success,
    Failure,
    Cancelled,
}
pub trait Dispatch: Send + Sync {
    fn intake_allowed(&self, user: &str, kind: ChatType, chat: &str) -> bool;
    fn authorized(&self, user: &str, kind: ChatType, chat: &str) -> bool;
    fn dispatch(&self, message: Inbound) -> Result<(), String>;
    fn report_failure(&self, reason: &str, retryable: bool);
    fn report_status(&self, status: ConnectionStatus, reason: Option<&str>);
}
pub fn dispatch_checked(host: &dyn Dispatch, message: Inbound) -> Result<(), String> {
    let chat = message.acl_chat_id.as_deref().unwrap_or(&message.chat_id);
    if message.user_id.is_empty()
        || chat.is_empty()
        || !host.intake_allowed(&message.user_id, message.chat_type, chat)
        || !host.authorized(&message.user_id, message.chat_type, chat)
    {
        return Err("platform intake denied".into());
    }
    host.dispatch(message)
}
pub trait PlatformAdapter: Send {
    fn connect(
        &mut self,
        host: std::sync::Arc<dyn Dispatch>,
        is_reconnect: bool,
    ) -> Result<bool, String>;
    fn disconnect(&mut self) -> Result<(), String>;
    fn send(&mut self, message: Outbound) -> Receipt;
    fn get_chat_info(&self, chat_id: &str) -> Result<ChatInfo, String>;
}
pub trait VoiceTransport: PlatformAdapter {
    fn begin_voice(
        &mut self,
        chat: &str,
        sample_rate: u32,
        channels: u16,
    ) -> Result<Option<String>, String>;
    fn write_voice(&mut self, stream: &str, chunk: &[u8]) -> Result<(), String>;
    fn end_voice(
        &mut self,
        stream: &str,
        interrupted: bool,
        error: Option<&str>,
    ) -> Result<(), String>;
}
pub trait EditTransport: PlatformAdapter {
    fn edit(&mut self, chat: &str, id: &str, text: &str, is_final: bool) -> Receipt;
}
pub trait DeleteTransport: PlatformAdapter {
    fn delete(&mut self, chat: &str, id: &str) -> bool;
}
pub trait ResumeTransport: PlatformAdapter {
    fn resume(&mut self, chat: &str, token: &str, reply_to: Option<&str>) -> Option<Receipt>;
}
pub trait TypingTransport: PlatformAdapter {
    fn typing(&mut self, chat: &str, active: bool, thread: Option<&str>);
}
pub trait ProcessingTransport: PlatformAdapter {
    fn processing_started(&mut self, chat: &str, id: Option<&str>);
    fn processing_finished(&mut self, chat: &str, id: Option<&str>, outcome: ProcessingOutcome);
}
pub struct ButtonPress {
    pub platform: String,
    pub chat_id: String,
    pub user_id: String,
    pub payload: String,
    pub message_id: Option<String>,
    pub thread_id: Option<String>,
}
pub struct RouteRequest {
    pub method: String,
    pub path: String,
    pub params: BTreeMap<String, String>,
    pub query: BTreeMap<String, String>,
    pub body: Vec<u8>,
    pub content_type: String,
}
pub struct RouteResponse {
    pub status: u16,
    pub body: Vec<u8>,
    pub content_type: String,
}
impl Default for RouteResponse {
    fn default() -> Self {
        Self {
            status: 200,
            body: vec![],
            content_type: "text/plain".into(),
        }
    }
}
#[derive(Default, Clone)]
pub struct PolicyEnv {
    pub dm_policy: String,
    pub group_policy: String,
    pub allow_from: String,
    pub group_allow_from: String,
    pub allow_all: String,
    pub case_insensitive: bool,
    pub wildcard: bool,
}
pub type CreateAdapter = fn(&PlatformSettings) -> Result<Box<dyn PlatformAdapter>, String>;
#[derive(Clone)]
pub struct AdapterFactory {
    pub name: String,
    pub create: CreateAdapter,
    pub cards: bool,
    pub access_policy: bool,
    pub streaming_voice: bool,
    pub policy_env: PolicyEnv,
    pub traits: Value,
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    HomeChat {
        chat_id,
        name => "Home",
        thread_id => null,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    Attachment {
        path,
        mime_type,
        text_inlined => null,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    ClarifyCard {
        session_key,
        clarify_id,
        choices,
        multi_select,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    ButtonPress {
        platform,
        chat_id,
        user_id,
        payload,
        message_id => null,
        thread_id => null,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    RouteRequest {
        method,
        path,
        params,
        query,
        body [bytes],
        content_type,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    RouteResponse {
        status => 200,
        body [bytes] => "",
        content_type => "text/plain",
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    PolicyEnv {
        dm_policy => "",
        group_policy => "",
        allow_from => "",
        group_allow_from => "",
        allow_all => "",
        case_insensitive => false,
        wildcard => false,
    }
}
