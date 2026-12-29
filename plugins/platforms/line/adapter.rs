//! LINE Messaging API. All I/O, channel locking and verification are explicit host capabilities.
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

pub const LINE_REPLY_URL: &str = "https://api.line.me/v2/bot/message/reply";
pub const LINE_PUSH_URL: &str = "https://api.line.me/v2/bot/message/push";
pub const LINE_LOADING_URL: &str = "https://api.line.me/v2/bot/chat/loading/start";
pub const LINE_BOT_INFO_URL: &str = "https://api.line.me/v2/bot/info";
pub const LINE_PER_BUBBLE_CHARS: usize = 5000;
pub const LINE_SAFE_BUBBLE_CHARS: usize = 4500;
pub const LINE_MAX_MESSAGES_PER_CALL: usize = 5;
pub const LINE_REPLY_TOKEN_TTL_SECONDS: u64 = 50;
pub const WEBHOOK_BODY_MAX_BYTES: usize = 1_048_576;
pub const DEFAULT_WEBHOOK_PORT: u16 = 8646;
pub const DEFAULT_WEBHOOK_PATH: &str = "/line/webhook";
pub const DEFAULT_MEDIA_PATH_PREFIX: &str = "/line/media";
pub const DEFAULT_SLOW_RESPONSE_THRESHOLD: f64 = 45.0;
pub const MEDIA_TOKEN_TTL_SECONDS: u64 = 1800;
pub const LINE_IMAGE_MAX_BYTES: u64 = 10 * 1024 * 1024;
pub const LINE_AV_MAX_BYTES: u64 = 200 * 1024 * 1024;
pub type SendResult = Result<Option<String>, String>;

fn string<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or_default()
}

fn remove_pairs(mut input: &str, delim: &str) -> String {
    let mut output = String::new();
    while let Some((before, tail)) = input.split_once(delim) {
        let Some((body, after)) = tail.split_once(delim) else {
            break;
        };
        output.push_str(before);
        if delim == "```" {
            let body =
                body.trim_start_matches(|c: char| c.is_ascii_alphanumeric() || "_+-".contains(c));
            output.push_str(
                body.strip_prefix('\n')
                    .unwrap_or(body)
                    .trim_end_matches('\n'),
            );
        } else if body.is_empty()
            || (delim.starts_with('*') && body.contains('\n'))
            || (delim == "*"
                && (body.trim() != body || before.ends_with('*') || after.starts_with('*')))
        {
            output.push_str(delim);
            input = tail;
            continue;
        } else {
            output.push_str(body);
        }
        input = after;
    }
    output.push_str(input);
    output
}

pub fn strip_markdown_preserving_urls(text: &str) -> String {
    let code = remove_pairs(&remove_pairs(text, "```"), "`");
    let mut input = code.as_str();
    let mut plain = String::new();
    while let Some((before, tail)) = input.split_once('[') {
        plain.push_str(before);
        if let Some((label, link)) = tail.split_once("](") {
            if let Some((url, after)) = link.split_once(')') {
                if !label.is_empty()
                    && !label.contains(']')
                    && !url.contains(char::is_whitespace)
                    && (url.starts_with("https://") || url.starts_with("http://"))
                {
                    plain.push_str(&format!("{label} ({url})"));
                    input = after;
                    continue;
                }
            }
        }
        plain.push('[');
        input = tail;
    }
    plain.push_str(input);
    remove_pairs(&remove_pairs(&plain, "**"), "*")
        .split('\n')
        .map(|line| {
            let title = line.trim_start_matches('#');
            let line = if (1..=6).contains(&(line.len() - title.len()))
                && title.starts_with(char::is_whitespace)
            {
                title.trim_start()
            } else {
                line
            };
            let trimmed = line.trim_start();
            if let Some(rest) = trimmed.strip_prefix(['-', '*', '+']) {
                if rest.starts_with(char::is_whitespace) {
                    return format!("• {}", rest.trim_start());
                }
            }
            line.to_owned()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn truncate(text: &str, max: usize, suffix: &str) -> String {
    if text.chars().nth(max).is_none() {
        return text.to_owned();
    }
    text.chars()
        .take(max.saturating_sub(suffix.chars().count()))
        .collect::<String>()
        + suffix
}

pub fn split_for_line(mut text: &str, max_chars: usize) -> Vec<String> {
    let mut chunks = Vec::new();
    if max_chars == 0 {
        return chunks;
    }
    while !text.is_empty() && chunks.len() < LINE_MAX_MESSAGES_PER_CALL {
        let Some((end, _)) = text.char_indices().nth(max_chars) else {
            chunks.push(text.to_owned());
            return chunks;
        };
        let head = &text[..end];
        let half = head.char_indices().nth(max_chars / 2).map_or(0, |(i, _)| i);
        let cut = ["\n\n", "\n", " "]
            .iter()
            .filter_map(|s| head.rfind(*s))
            .find(|i| *i >= half)
            .or_else(|| head.rfind(' '))
            .filter(|i| *i > 0)
            .unwrap_or(end);
        chunks.push(head[..cut].trim_end().to_owned());
        text = text[cut..].trim_start();
    }
    if !text.is_empty() {
        if let Some(last) = chunks.last_mut() {
            *last = last
                .chars()
                .take(max_chars - 1)
                .collect::<String>()
                .trim_end()
                .to_owned()
                + "…";
        }
    }
    chunks
}

fn text_message(text: &str) -> Value {
    json!({"type":"text", "text":truncate(text, LINE_PER_BUBBLE_CHARS, "…")})
}
pub fn text_messages(text: &str) -> Vec<Value> {
    split_for_line(
        &strip_markdown_preserving_urls(text),
        LINE_SAFE_BUBBLE_CHARS,
    )
    .iter()
    .map(|s| text_message(s))
    .collect()
}
pub fn build_postback_button_message(text: &str, label: &str, id: &str) -> Value {
    let label = if label.is_empty() {
        "Get answer"
    } else {
        label
    };
    json!({"type":"template","altText":truncate(text,400,"..."),"template":{
        "type":"buttons","text":truncate(text,160,"..."),"actions":[{
            "type":"postback","label":truncate(label,20,""),"displayText":truncate(label,300,""),
            "data":json!({"action":"show_response","request_id":id}).to_string()
        }]
    }})
}

pub struct Config {
    token: String,
    secret: String,
    pub host: String,
    pub port: u16,
    pub webhook_path: String,
    pub public_url: String,
    pub allow_all: bool,
    pub allowed_users: HashSet<String>,
    pub allowed_groups: HashSet<String>,
    pub allowed_rooms: HashSet<String>,
    pub slow_response_threshold: f64,
    pub pending_text: String,
    pub button_label: String,
    pub delivered_text: String,
    pub expired_text: String,
    pub interrupted_text: String,
}

impl Config {
    /// env is a scoped snapshot, not the process environment.
    pub fn new(extra: &Value, env: &Value) -> Self {
        let read = |key: &str, default: &str| {
            let name = format!("LINE_{}", key.to_uppercase());
            let value = string(env, &name);
            if !value.is_empty() {
                return value.trim().to_owned();
            }
            match &extra[key] {
                Value::String(s) => s.trim().to_owned(),
                Value::Number(n) => n.to_string(),
                Value::Bool(b) => b.to_string(),
                _ => default.to_owned(),
            }
        };
        let list = |key: &str| {
            let csv = read(key, "");
            csv.split(',')
                .chain(
                    extra[key]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str),
                )
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .collect()
        };
        Self {
            token: read("channel_access_token", ""),
            secret: read("channel_secret", ""),
            host: read("host", ""),
            port: read("port", "").parse().unwrap_or(DEFAULT_WEBHOOK_PORT),
            webhook_path: extra["webhook_path"]
                .as_str()
                .unwrap_or(DEFAULT_WEBHOOK_PATH)
                .to_owned(),
            public_url: read("public_url", "").trim_end_matches('/').to_owned(),
            allow_all: matches!(
                read("allow_all_users", "").to_ascii_lowercase().as_str(),
                "1" | "true" | "yes" | "on"
            ),
            allowed_users: list("allowed_users"),
            allowed_groups: list("allowed_groups"),
            allowed_rooms: list("allowed_rooms"),
            slow_response_threshold: read("slow_response_threshold", "")
                .parse::<f64>()
                .ok()
                .filter(|n| n.is_finite())
                .unwrap_or(DEFAULT_SLOW_RESPONSE_THRESHOLD),
            pending_text: read("pending_text", "Still thinking…"),
            button_label: read("button_label", "Get answer"),
            delivered_text: read("delivered_text", "Already delivered."),
            expired_text: read("expired_text", "This request has expired."),
            interrupted_text: read("interrupted_text", "Request interrupted."),
        }
    }
    pub fn allowed_for_source(&self, source: &Value) -> bool {
        let (id, kind) = resolve_chat(source);
        !id.is_empty()
            && (self.allow_all
                || match kind {
                    "group" => self.allowed_groups.contains(id),
                    "room" => self.allowed_rooms.contains(id),
                    _ => self.allowed_users.contains(id),
                })
    }
}
pub fn resolve_chat(source: &Value) -> (&str, &'static str) {
    match string(source, "type") {
        "user" => (string(source, "userId"), "dm"),
        "group" => (string(source, "groupId"), "group"),
        "room" => (string(source, "roomId"), "room"),
        _ => ("", "dm"),
    }
}
pub fn validate_config(config: &Config) -> bool {
    !config.token.is_empty() && !config.secret.is_empty()
}
pub fn check_requirements(env: &Value) -> bool {
    validate_config(&Config::new(&Value::Null, env))
}

/// Implement with a trusted HMAC-SHA256 verifier over the exact bytes, comparing
/// the Base64 signature in constant time. An unavailable verifier must return Err.
pub trait SignatureVerifier {
    fn verify(&self, body: &[u8], signature: &str, secret: &str) -> Result<bool, String>;
}
pub fn verify_line_signature(
    verifier: &dyn SignatureVerifier,
    body: &[u8],
    signature: &str,
    secret: &str,
) -> bool {
    !signature.trim().is_empty()
        && !secret.trim().is_empty()
        && matches!(verifier.verify(body, signature, secret), Ok(true))
}

/// Use TLS with no credential forwarding across redirects. None specifies GET,
/// Some specifies a JSON POST. Return Err on non-2xx or transport failure.
pub trait Transport {
    fn request(
        &mut self,
        url: &str,
        bearer: &str,
        payload: Option<Value>,
        timeout_seconds: u64,
    ) -> Result<Vec<u8>, String>;
}
pub trait Host: Transport {
    /// Acquire the channel lock and bind webhook, health and media routes atomically.
    fn open(&mut self, lock: &str, host: &str, port: u16, webhook: &str) -> Result<(), String>;
    fn close(&mut self);
    /// Return a fresh URL-safe token with 32 random bytes from the system CSPRNG.
    fn random_token(&mut self) -> Result<String, String>;
    fn cache_media(
        &mut self,
        kind: &str,
        name: &str,
        bytes: &[u8],
    ) -> Result<(String, String), String>;
    fn dispatch(&mut self, event: Value) -> Result<(), String>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Pending,
    Ready,
    Delivered,
    Error,
}
pub struct CacheEntry {
    pub state: State,
    pub chat_id: String,
    pub payload: String,
}
#[derive(Default)]
pub struct RequestCache(HashMap<String, CacheEntry>);
impl RequestCache {
    pub fn register_pending(&mut self, chat: &str, id: &str) -> bool {
        if id.is_empty() || self.0.contains_key(id) {
            return false;
        }
        self.0.insert(
            id.to_owned(),
            CacheEntry {
                state: State::Pending,
                chat_id: chat.to_owned(),
                payload: String::new(),
            },
        );
        true
    }
    pub fn get(&self, id: &str) -> Option<&CacheEntry> {
        self.0.get(id)
    }
    fn finish(&mut self, id: &str, state: State, payload: &str) {
        if let Some(entry) = self.0.get_mut(id).filter(|e| e.state == State::Pending) {
            entry.state = state;
            entry.payload = payload.to_owned();
        }
    }
    pub fn set_ready(&mut self, id: &str, payload: &str) {
        self.finish(id, State::Ready, payload);
    }
    pub fn set_error(&mut self, id: &str, message: &str) {
        self.finish(id, State::Error, message);
    }
    pub fn mark_delivered(&mut self, id: &str) {
        if let Some(entry) = self
            .0
            .get_mut(id)
            .filter(|e| matches!(e.state, State::Ready | State::Error))
        {
            entry.state = State::Delivered;
        }
    }
}

pub struct LineAdapter<H: Host> {
    config: Config,
    host: H,
    connected: bool,
    bot: String,
    dedup: VecDeque<String>,
    replies: HashMap<String, (String, Instant)>,
    pending: HashMap<String, String>,
    cache: RequestCache,
    media: HashMap<String, (Media, Instant)>,
    home: PathBuf,
    pub shared_ingress_base: Option<String>,
}

pub enum Media {
    File(std::fs::File, String),
    Preview(&'static [u8]),
}

impl<H: Host> LineAdapter<H> {
    pub fn new(config: Config, host: H, amateras_home: PathBuf) -> Self {
        Self {
            config,
            host,
            home: amateras_home,
            connected: false,
            bot: String::new(),
            dedup: VecDeque::new(),
            replies: HashMap::new(),
            pending: HashMap::new(),
            cache: RequestCache::default(),
            media: HashMap::new(),
            shared_ingress_base: None,
        }
    }
    pub fn connect(&mut self) -> Result<(), String> {
        if self.connected {
            return Ok(());
        }
        let c = &self.config;
        if !validate_config(c) {
            return Err("LINE channel credentials required".into());
        }
        let hash = format!("{:x}", Sha256::digest(c.token.as_bytes()));
        self.host
            .open(&hash[..16], &c.host, c.port, &c.webhook_path)?;
        self.connected = true;
        self.bot = self
            .host
            .request(LINE_BOT_INFO_URL, &c.token, None, 10)
            .ok()
            .and_then(|data| serde_json::from_slice::<Value>(&data).ok())
            .map(|info| string(&info, "userId").to_owned())
            .unwrap_or_default();
        Ok(())
    }
    pub fn disconnect(&mut self) {
        if self.connected {
            self.host.close();
        }
        self.connected = false;
        self.media.clear();
        self.replies.clear();
        self.pending.clear();
        self.cache = RequestCache::default();
    }
    pub fn is_connected(&self) -> bool {
        self.connected
    }
    pub fn handle_health(&self) -> Value {
        json!({"status":"ok","platform":"line"})
    }

    pub fn handle_webhook(
        &mut self,
        body: &[u8],
        signature: &str,
        verifier: &dyn SignatureVerifier,
    ) -> (u16, &'static str) {
        if !self.connected {
            return (503, "unavailable");
        }
        if body.len() > WEBHOOK_BODY_MAX_BYTES {
            return (413, "payload too large");
        }
        if !verify_line_signature(verifier, body, signature, &self.config.secret) {
            return (401, "invalid signature");
        }
        let Ok(payload) = serde_json::from_slice::<Value>(body) else {
            return (400, "bad json");
        };
        if !payload.is_object() {
            return (400, "bad json");
        }
        if let Some(events) = payload["events"].as_array() {
            for event in events {
                self.dispatch_event(event);
            }
        }
        (200, "ok")
    }
    fn dispatch_event(&mut self, event: &Value) {
        let id = string(event, "webhookEventId");
        if !id.is_empty() {
            if self.dedup.iter().any(|x| x == id) {
                return;
            }
            if self.dedup.len() >= 1000 {
                self.dedup.pop_front();
            }
            self.dedup.push_back(id.to_owned());
        }
        let source = &event["source"];
        let user = string(source, "userId");
        if (!self.bot.is_empty() && self.bot == user) || !self.config.allowed_for_source(source) {
            return;
        }
        let (chat, kind) = resolve_chat(source);
        let reply = string(event, "replyToken");
        match string(event, "type") {
            "postback" => {
                self.postback(chat, reply, string(&event["postback"], "data"));
                return;
            }
            "message" => {}
            _ => return,
        }
        if !reply.is_empty() {
            self.replies
                .insert(chat.into(), (reply.into(), Instant::now()));
        }
        let user = if user.is_empty() { chat } else { user };
        let msg = &event["message"];
        let mid = string(msg, "id");
        let ty = string(msg, "type");
        let mut urls = Vec::new();
        let mut types = Vec::new();
        let text = match ty {
            "text" => string(msg, "text").to_owned(),
            "image" | "audio" | "video" | "file" => {
                if let Some((path, mime)) = self.download_media(msg, mid, ty) {
                    urls.push(path);
                    types.push(mime);
                }
                format!("[{ty}]")
            }
            "sticker" => {
                let words = msg["keywords"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join(", ");
                if words.is_empty() {
                    "[sticker]".into()
                } else {
                    format!("[sticker: {words}]").replace('@', "＠")
                }
            }
            "location" => format!(
                "[location: {} {}]",
                string(msg, "title"),
                string(msg, "address")
            )
            .replace('@', "＠"),
            _ => format!("[unsupported message type: {ty}]").replace('@', "＠"),
        };
        let message_type = match ty {
            "image" => "photo",
            "audio" => "voice",
            "file" => "document",
            "location" | "sticker" | "video" => ty,
            _ => "text",
        };
        if kind == "dm" {
            self.send_typing(chat, 60);
        }
        let _ = self
            .host
            .dispatch(json!({"text":text,"message_type":message_type,
            "source":{"platform":"line","chat_id":chat,"chat_type":kind,"user_id":user,
                "user_name":user,"chat_name":chat,"message_id":mid},
            "raw_message":event,"message_id":mid,"media_urls":urls,"media_types":types}));
    }
    fn download_media(&mut self, msg: &Value, id: &str, ty: &str) -> Option<(String, String)> {
        if id.is_empty()
            || !id.bytes().all(|b| b.is_ascii_digit())
            || (id.len() > 1 && id.starts_with('0'))
        {
            return None;
        }
        let url = format!("https://api-data.line.me/v2/bot/message/{id}/content");
        let data = self.host.request(&url, &self.config.token, None, 30).ok()?;
        let name = match ty {
            "image" => "image.jpg",
            "video" => "video.mp4",
            "audio" => "audio.m4a",
            _ => msg["fileName"]
                .as_str()
                .or_else(|| msg["file_name"].as_str())
                .filter(|n| !matches!(*n, "" | "." | "..") && !n.contains(['/', '\\', '\0']))
                .unwrap_or("line_file.bin"),
        };
        self.host.cache_media(ty, name, &data).ok()
    }
    fn reply(&mut self, token: &str, msgs: &[Value]) -> bool {
        self.host
            .request(
                LINE_REPLY_URL,
                &self.config.token,
                Some(json!({"replyToken":token,"messages":msgs})),
                15,
            )
            .is_ok()
    }
    fn push(&mut self, chat: &str, msgs: &[Value]) -> bool {
        self.host
            .request(
                LINE_PUSH_URL,
                &self.config.token,
                Some(json!({"to":chat,"messages":msgs})),
                15,
            )
            .is_ok()
    }
    fn postback(&mut self, chat: &str, token: &str, data: &str) {
        if token.is_empty() {
            return;
        }
        let Ok(parsed) = serde_json::from_str::<Value>(data) else {
            return;
        };
        let id = if parsed["action"] == "show_response" {
            string(&parsed, "request_id")
        } else {
            ""
        };
        let entry = self.cache.get(id).filter(|e| e.chat_id == chat);
        let state = entry.map(|e| e.state);
        let messages = match state {
            Some(State::Ready) => text_messages(&entry.unwrap().payload),
            Some(State::Error) => vec![text_message(&entry.unwrap().payload)],
            Some(State::Pending) => vec![text_message(&self.config.pending_text)],
            Some(State::Delivered) => vec![text_message(&self.config.delivered_text)],
            None => vec![text_message(&self.config.expired_text)],
        };
        let delivered = self.reply(token, &messages)
            || (state == Some(State::Ready) && self.push(chat, &messages));
        if delivered && matches!(state, Some(State::Ready | State::Error)) {
            self.cache.mark_delivered(id);
            if self.pending.get(chat).is_some_and(|current| current == id) {
                self.pending.remove(chat);
            }
        }
    }
    fn consume_reply_token(&mut self, chat: &str) -> Option<String> {
        self.replies
            .remove(chat)
            .filter(|(_, start)| start.elapsed().as_secs() < LINE_REPLY_TOKEN_TTL_SECONDS)
            .map(|(token, _)| token)
    }
    pub fn send(&mut self, chat: &str, content: &str, metadata: &Value) -> SendResult {
        if !self.connected {
            return Err("LINE adapter not connected".into());
        }
        if metadata["_interim_send"] != true && !content.starts_with(['⚡', '⏳', '⏩', '💾'])
        {
            if let Some(id) = self.pending.get(chat) {
                if self
                    .cache
                    .get(id)
                    .is_some_and(|e| e.state == State::Pending)
                {
                    self.cache.set_ready(id, content);
                    return Ok(Some(id.clone()));
                }
                self.pending.remove(chat);
            }
        }
        self.send_messages(chat, &text_messages(content), false, true)
    }
    pub fn send_messages(
        &mut self,
        chat: &str,
        msgs: &[Value],
        force_push: bool,
        text: bool,
    ) -> SendResult {
        if !self.connected {
            return Err("LINE adapter not connected".into());
        }
        if msgs.is_empty() {
            return Ok(None);
        }
        let token = self.consume_reply_token(chat);
        for (i, batch) in msgs.chunks(LINE_MAX_MESSAGES_PER_CALL).enumerate() {
            if i == 0 && !force_push {
                if let Some(ref token) = token {
                    if self.reply(token, batch) {
                        if text {
                            return Ok(Some(token.clone()));
                        }
                        continue;
                    }
                }
            }
            if !self.push(chat, batch) {
                return Err("LINE push failed".into());
            }
        }
        Ok(None)
    }
    pub fn send_typing(&mut self, chat: &str, seconds: u32) {
        if self.connected && chat.starts_with('U') {
            let secs = (seconds / 5).clamp(1, 12) * 5;
            let _ = self.host.request(
                LINE_LOADING_URL,
                &self.config.token,
                Some(json!({"chatId":chat,"loadingSeconds":secs})),
                5,
            );
        }
    }
    /// Called on the gateway's typing timer only while this chat is active.
    pub fn keep_typing(&mut self, chat: &str) -> SendResult {
        self.send_typing(chat, 60);
        let threshold = self.config.slow_response_threshold;
        if threshold <= 0.0
            || self.pending.contains_key(chat)
            || !self
                .replies
                .get(chat)
                .is_some_and(|(_, start)| start.elapsed().as_secs_f64() >= threshold)
        {
            return Ok(None);
        }
        let id = self.host.random_token()?;
        let Some(token) = self.consume_reply_token(chat) else {
            return Ok(None);
        };
        if !self.cache.register_pending(chat, &id) {
            return Err("Invalid request id".into());
        }
        let button = build_postback_button_message(
            &self.config.pending_text,
            &self.config.button_label,
            &id,
        );
        if !self.reply(&token, &[button]) {
            self.cache.0.remove(&id);
            return Err("LINE button failed".into());
        }
        self.pending.insert(chat.into(), id.clone());
        Ok(Some(id))
    }
    pub fn interrupt_session_activity(&mut self, chat: &str) {
        if let Some(id) = self.pending.remove(chat) {
            self.cache.set_error(&id, &self.config.interrupted_text);
        }
    }
    pub fn get_chat_info(&self, chat: &str) -> Value {
        let kind = match chat.as_bytes().first() {
            Some(b'C') => "group",
            Some(b'R') => "channel",
            _ => "dm",
        };
        json!({"name":chat,"type":kind})
    }
    pub fn format_message(&self, content: &str) -> String {
        strip_markdown_preserving_urls(content)
    }

    fn register_media(&mut self, file: Media, name: &str) -> Result<String, String> {
        if !self.connected {
            return Err("LINE adapter not connected".into());
        }
        let c = &self.config;
        let base = if !c.public_url.is_empty() {
            c.public_url.clone()
        } else if let Some(url) = &self.shared_ingress_base {
            url.trim_end_matches('/').to_owned()
        } else if matches!(c.host.as_str(), "" | "0.0.0.0" | "::") {
            return Err("LINE_PUBLIC_URL required".into());
        } else if c.port == 443 {
            format!("https://{}", c.host)
        } else {
            format!("https://{}:{}", c.host, c.port)
        };
        if !base.starts_with("https://") || base.len() == 8 {
            return Err("LINE requires HTTPS".into());
        }
        self.expire_media();
        let token = self.host.random_token()?;
        if token.len() < 43
            || !token
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
            || self.media.contains_key(&token)
        {
            return Err("Invalid media token".into());
        }
        let mut encoded = String::new();
        for b in name.bytes() {
            if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
                encoded.push(b as char);
            } else {
                encoded.push_str(&format!("%{b:02X}"));
            }
        }
        let url = format!("{base}{DEFAULT_MEDIA_PATH_PREFIX}/{token}/{encoded}");
        self.media.insert(
            token,
            (
                file,
                Instant::now() + Duration::from_secs(MEDIA_TOKEN_TTL_SECONDS),
            ),
        );
        Ok(url)
    }
    /// Keep an open handle so removing a staged path cannot redirect the URL to a new file.
    fn serve_file(&mut self, path: &Path, max: u64) -> Result<String, String> {
        let resolved = path.canonicalize().map_err(|_| "LINE file missing")?;
        if !resolved.is_file()
            || ![
                std::env::temp_dir(),
                PathBuf::from("/tmp"),
                self.home.clone(),
            ]
            .iter()
            .filter_map(|root| root.canonicalize().ok())
            .any(|root| root.parent().is_some() && resolved.starts_with(root))
        {
            return Err("LINE file outside media roots".into());
        }
        let file = std::fs::File::open(&resolved).map_err(|_| "LINE file unreadable")?;
        let meta = file.metadata().map_err(|_| "LINE metadata unavailable")?;
        if !meta.is_file() || meta.len() > max {
            return Err("LINE media exceeds size limit".into());
        }
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("file.bin");
        self.register_media(Media::File(file, name.into()), name)
    }
    pub fn expire_media(&mut self) {
        let now = Instant::now();
        self.media.retain(|_, (_, expiry)| *expiry > now);
    }
    /// The host must rewind the file before each response and infer MIME from its filename.
    pub fn handle_media(&mut self, token: &str) -> Result<&mut Media, u16> {
        if self
            .media
            .get(token)
            .is_some_and(|(_, expiry)| *expiry <= Instant::now())
        {
            self.media.remove(token);
            return Err(410);
        }
        self.media.get_mut(token).map(|(file, _)| file).ok_or(404)
    }
    pub fn send_image_file(
        &mut self,
        chat: &str,
        path: &Path,
        caption: Option<&str>,
    ) -> SendResult {
        let url = self.serve_file(path, LINE_IMAGE_MAX_BYTES)?;
        let mut msgs = vec![json!({"type":"image","originalContentUrl":url,"previewImageUrl":url})];
        if let Some(text) = caption.filter(|s| !s.is_empty()) {
            msgs.push(text_message(text));
        }
        self.send_messages(chat, &msgs, false, false)
    }
    pub fn send_voice(&mut self, chat: &str, path: &Path, duration_ms: u64) -> SendResult {
        let url = self.serve_file(path, LINE_AV_MAX_BYTES)?;
        let msg = json!({"type":"audio","originalContentUrl":url,"duration":duration_ms});
        self.send_messages(chat, &[msg], false, false)
    }
    pub fn send_video(&mut self, chat: &str, path: &Path, preview: Option<&Path>) -> SendResult {
        let url = self.serve_file(path, LINE_AV_MAX_BYTES)?;
        let preview_url = match preview.filter(|p| p.is_file()) {
            Some(p) => self.serve_file(p, LINE_IMAGE_MAX_BYTES)?,
            None => self.register_media(Media::Preview(FALLBACK_PNG_PREVIEW), "preview.png")?,
        };
        let msg = json!({"type":"video","originalContentUrl":url,"previewImageUrl":preview_url});
        self.send_messages(chat, &[msg], false, false)
    }
}
impl<H: Host> Drop for LineAdapter<H> {
    fn drop(&mut self) {
        self.disconnect();
    }
}

const FALLBACK_PNG_PREVIEW: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4,
    0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0x00, 0x01, 0x00, 0x00,
    0x00, 0x05, 0x00, 0x01, 0x00, 0x37, 0x7a, 0x7f, 0xf2, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e,
    0x44, 0xae, 0x42, 0x60, 0x82,
];

pub fn standalone_send(
    transport: &mut dyn Transport,
    config: &Config,
    chat: &str,
    message: &str,
    media_count: usize,
) -> SendResult {
    if config.token.is_empty() || chat.is_empty() {
        return Err("LINE standalone send: missing token or chat_id".into());
    }
    let mut msgs = text_messages(message);
    if msgs.is_empty() {
        msgs.push(text_message(""));
    }
    if media_count > 0 {
        msgs.push(text_message(&format!(
            "{media_count} attachment(s) could not be delivered."
        )));
        msgs.truncate(LINE_MAX_MESSAGES_PER_CALL);
    }
    transport
        .request(
            LINE_PUSH_URL,
            &config.token,
            Some(json!({"to":chat,"messages":msgs})),
            15,
        )
        .map(|_| None)
        .map_err(|_| "LINE push failed".into())
}

pub fn env_enablement(env: &Value) -> Option<Value> {
    if !check_requirements(env) {
        return None;
    }
    let mut extra = json!({});
    for (name, key) in [("LINE_HOST", "host"), ("LINE_PUBLIC_URL", "public_url")] {
        let value = string(env, name);
        if !value.is_empty() {
            extra[key] = json!(value);
        }
    }
    if let Ok(port) = string(env, "LINE_PORT").parse::<u16>() {
        extra["port"] = json!(port);
    }
    let home = string(env, "LINE_HOME_CHANNEL");
    let mut config = json!({"extra":extra});
    if !home.is_empty() {
        config["home_channel"] = json!(home);
    }
    Some(config)
}

pub const SETUP_PROMPTS: &[(&str, &str, bool)] = &[
    ("LINE_CHANNEL_ACCESS_TOKEN", "Channel access token", true),
    ("LINE_CHANNEL_SECRET", "Channel secret", true),
    ("LINE_PUBLIC_URL", "Public HTTPS base URL (optional)", false),
    (
        "LINE_ALLOWED_USERS",
        "Allowed user IDs (comma-separated)",
        false,
    ),
];
pub fn interactive_setup(
    mut prompt: impl FnMut(&str, &str, bool) -> Option<String>,
    mut save: impl FnMut(&str, &str),
) {
    for &(key, question, secret) in SETUP_PROMPTS {
        if let Some(value) = prompt(key, question, secret).filter(|s| !s.is_empty()) {
            save(key, &value);
        }
    }
}

pub fn register() -> Value {
    json!({"name":"line","label":"LINE","emoji":"💚","pii_safe":false,"allow_update_command":true,
        "dashboard_description":"Use Amateras from LINE via the LINE Messaging API webhook.",
        "required_env":["LINE_CHANNEL_ACCESS_TOKEN","LINE_CHANNEL_SECRET"],
        "cron_deliver_env_var":"LINE_HOME_CHANNEL","allowed_users_env":"LINE_ALLOWED_USERS",
        "allow_all_env":"LINE_ALLOW_ALL_USERS","max_message_length":LINE_SAFE_BUBBLE_CHARS,
        "platform_hint":"Use plain text and bare URLs. LINE accepts five bubbles per reply with a 5000-character limit per bubble. Media requires a public HTTPS host. Slow responses use a Get answer button."})
}
