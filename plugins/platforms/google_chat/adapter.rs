//! Google Chat ingress and REST request translation. Credentials, authenticated
//! transports and callback admission are supplied by the embedding runtime.
use super::{
    cards::{card_spec_to_cards_v2, format_message},
    oauth::{write_private_json, OAuthClient, OAuthStore},
    setup_files::handle_setup_files_command,
};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    path::{Path, PathBuf},
    time::Duration,
};

pub const MAX_TEXT_LENGTH: usize = 4000;
pub const CHAT_SCOPES: &[&str] = &[
    "https://www.googleapis.com/auth/chat.bot",
    "https://www.googleapis.com/auth/pubsub",
];
pub fn register() -> Value {
    json!({"name":"google_chat","label":"Google Chat","emoji":"💬","max_message_length":MAX_TEXT_LENGTH,
        "allowed_users_env":"GOOGLE_CHAT_ALLOWED_USERS","allow_all_env":"GOOGLE_CHAT_ALLOW_ALL_USERS",
        "cron_deliver_env_var":"GOOGLE_CHAT_HOME_CHANNEL","allow_update_command":true})
}
fn text(v: &Value) -> &str {
    v.as_str().unwrap_or_default().trim()
}
fn first<'a>(v: &'a Value, keys: &[&str]) -> &'a str {
    keys.iter()
        .map(|&k| text(&v[k]))
        .find(|s| !s.is_empty())
        .unwrap_or_default()
}
fn resource(id: &str) -> bool {
    !id.is_empty()
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
}
pub fn valid_chat(chat: &str) -> bool {
    chat.split_once('/')
        .is_some_and(|(kind, id)| matches!(kind, "spaces" | "users") && resource(id))
}
fn valid_thread(chat: &str, thread: &str) -> bool {
    thread.is_empty()
        || (chat.starts_with("spaces/")
            && thread
                .strip_prefix(chat)
                .and_then(|s| s.strip_prefix("/threads/"))
                .is_some_and(resource))
}
fn valid_message(chat: &str, id: &str) -> bool {
    valid_chat(chat)
        && id
            .strip_prefix(chat)
            .and_then(|s| s.strip_prefix("/messages/"))
            .is_some_and(|s| !s.is_empty() && s.split('.').all(resource))
}
pub fn env_enablement(env: &Value) -> Option<Value> {
    let mut out = json!({});
    for key in [
        "project_id",
        "subscription_name",
        "http_events_url",
        "http_events_audience",
        "http_events_service_account_email",
        "max_messages",
        "max_bytes",
        "bootstrap_spaces",
        "allowed_users",
        "allow_all_users",
        "home_channel",
    ] {
        let k = format!("GOOGLE_CHAT_{}", key.to_ascii_uppercase());
        let s = text(&env[&k]);
        if !s.is_empty() {
            out[key] = s.into();
        }
    }
    for (key, fallback) in [
        ("project_id", "GOOGLE_CLOUD_PROJECT"),
        ("subscription_name", "GOOGLE_CHAT_SUBSCRIPTION"),
    ] {
        if out[key].is_null() && !text(&env[fallback]).is_empty() {
            out[key] = env[fallback].clone();
        }
    }
    validate_config(&out).ok().map(|_| out)
}
pub fn validate_config(cfg: &Value) -> Result<(String, Option<String>), String> {
    let project = text(&cfg["project_id"]);
    let sub = text(&cfg["subscription_name"]);
    if !sub.is_empty() {
        let parts = sub.split('/').collect::<Vec<_>>();
        if parts.len() != 4
            || parts[0] != "projects"
            || parts[2] != "subscriptions"
            || parts[1].is_empty()
            || parts[3].is_empty()
            || parts.iter().any(|v| {
                *v == ".."
                    || *v == "."
                    || v.chars().any(|c| c.is_whitespace() || "?#%\\".contains(c))
            })
        {
            return Err("invalid Google Chat subscription".into());
        }
        if !project.is_empty() && project != parts[1] {
            return Err("subscription project mismatch".into());
        }
        return Ok((parts[1].to_owned(), Some(sub.into())));
    }
    if text(&cfg["http_events_url"]).is_empty() {
        return Err("missing Google Chat HTTP or Pub/Sub configuration".into());
    }
    Ok((project.into(), None))
}
pub fn is_google_owned_host(uri: &str) -> bool {
    if uri
        .chars()
        .any(|c| c.is_control() || c.is_whitespace() || c == '\\')
    {
        return false;
    }
    let Some(rest) = uri.strip_prefix("https://") else {
        return false;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host = authority
        .strip_suffix(":443")
        .unwrap_or(authority)
        .to_ascii_lowercase();
    host.split('.').all(|part| {
        !part.is_empty() && part.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
    }) && [
        "googleapis.com",
        "chat.google.com",
        "drive.google.com",
        "docs.google.com",
        "lh3.googleusercontent.com",
        "lh4.googleusercontent.com",
        "lh5.googleusercontent.com",
        "lh6.googleusercontent.com",
    ]
    .iter()
    .any(|&s| host == s || host.ends_with(&format!(".{s}")))
}
pub fn chunk_text(mut text: &str) -> Vec<String> {
    let mut out = Vec::new();
    while !text.is_empty() {
        let Some((limit, _)) = text.char_indices().nth(MAX_TEXT_LENGTH) else {
            out.push(text.into());
            break;
        };
        let cut = text[..limit]
            .rfind('\n')
            .filter(|&i| text[..i].chars().count() >= MAX_TEXT_LENGTH / 2)
            .unwrap_or(limit);
        out.push(text[..cut].into());
        text = text[cut..].trim_start();
    }
    out
}
fn attach_thread(mut body: Value, thread: &str) -> Value {
    if !thread.is_empty() {
        body["thread"] = json!({"name":thread});
    }
    body
}
fn create_kwargs(chat: &str, body: Value) -> Value {
    let mut request = json!({"parent":chat,"body":body});
    if !text(&body["thread"]["name"]).is_empty() {
        request["messageReplyOption"] = "REPLY_MESSAGE_FALLBACK_TO_NEW_THREAD".into();
    }
    request
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChatError {
    Unauthorized,
    InvalidResource,
    InvalidPayload,
    Forbidden,
    NotFound,
    Transport,
    Http(u16),
    Unavailable,
    Refused,
}
impl ChatError {
    pub fn retryable(self) -> bool {
        matches!(
            self,
            Self::Transport | Self::Http(429 | 500 | 502 | 503 | 504)
        )
    }
}
pub type ChatResult<T> = Result<T, ChatError>;
/// Verify the signature, issuer, expiry and audience using a trusted provider
/// library before returning claims. Pub/Sub verification binds the original
/// bytes to the selected subscription. No unverified fallback is provided.
pub trait InboundAuth {
    fn verify_id_token(&mut self, _token: &str, _audience: &str) -> ChatResult<Value> {
        Err(ChatError::Unauthorized)
    }
    fn verify_pubsub(&mut self, _subscription: &str, _payload: &[u8]) -> ChatResult<()> {
        Err(ChatError::Unauthorized)
    }
}
/// All methods operate on explicitly authenticated clients. Download methods
/// must reject redirects, enforce the byte limit and return a local cache path.
pub trait Transport {
    fn call(&mut self, operation: &str, params: &Value) -> ChatResult<Value>;
    fn wait(&mut self, delay: Duration) {
        std::thread::sleep(delay);
    }
    fn download(
        &mut self,
        _source: &str,
        _target: &str,
        _mime: &str,
        _name: &str,
        _limit: usize,
    ) -> ChatResult<String> {
        Err(ChatError::Unavailable)
    }
    fn upload(
        &mut self,
        _user: &Value,
        _chat: &str,
        _filename: &str,
        _mime: &str,
        _data: &[u8],
    ) -> ChatResult<Value> {
        Err(ChatError::Unavailable)
    }
    fn create_as_user(&mut self, _user: &Value, _request: &Value) -> ChatResult<Value> {
        Err(ChatError::Unavailable)
    }
}
pub fn verify_http_event_request(
    config: &Value,
    header: &str,
    auth: &mut dyn InboundAuth,
) -> ChatResult<()> {
    let audience = first(config, &["http_events_audience", "http_events_url"]);
    let accounts = text(&config["http_events_service_account_email"]);
    if audience.is_empty() || accounts.is_empty() || text(&config["http_events_url"]).is_empty() {
        return Err(ChatError::Unauthorized);
    }
    let token = header
        .strip_prefix("Bearer ")
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.chars().any(char::is_whitespace))
        .ok_or(ChatError::Unauthorized)?;
    let claims = auth
        .verify_id_token(token, audience)
        .map_err(|_| ChatError::Unauthorized)?;
    let email = text(&claims["email"]);
    if email.is_empty()
        || claims["email_verified"] != true
        || claims["aud"] != audience
        || !accounts
            .split(',')
            .any(|v| v.trim().eq_ignore_ascii_case(email))
    {
        return Err(ChatError::Unauthorized);
    }
    Ok(())
}
pub fn extract_message_payload(envelope: &Value) -> Option<Value> {
    let wrapper = &envelope["chat"]["messagePayload"];
    let (mut msg, space) = if wrapper["message"].is_object() {
        (wrapper["message"].clone(), wrapper["space"].clone())
    } else if envelope["message"].is_object() {
        if envelope["type"] != "MESSAGE" {
            return None;
        }
        (envelope["message"].clone(), envelope["space"].clone())
    } else if envelope.get("event_type").is_some() || envelope.get("sender_email").is_some() {
        if envelope.get("event_type").is_some() && envelope["event_type"] != "MESSAGE" {
            return None;
        }
        let email = text(&envelope["sender_email"]);
        let sender = format!(
            "users/relay-{}",
            (if email.is_empty() { "unknown" } else { email })
                .replace('@', "_at_")
                .replace('.', "_")
        );
        let mut row = json!({"name":text(&envelope["message_name"]),"sender":{"name":sender,"email":email,
            "displayName":first(envelope,&["sender_display_name","sender_email"]),
            "type":if text(&envelope["sender_type"]).eq_ignore_ascii_case("BOT"){"BOT"}else{"HUMAN"}},
            "text":envelope["text"],"argumentText":envelope["text"]});
        if !text(&envelope["thread_name"]).is_empty() {
            row["thread"] = json!({"name":envelope["thread_name"]});
        }
        (
            row,
            json!({"name":envelope["space_name"],"spaceType":envelope["space_type"]}),
        )
    } else {
        return None;
    };
    if space.is_object() && !text(&space["name"]).is_empty() {
        msg["space"] = space;
    }
    Some(msg)
}
pub struct ThreadCountStore {
    path: PathBuf,
    counts: Value,
}
impl ThreadCountStore {
    pub fn load(home: &Path) -> Self {
        let path = home.join("google_chat_thread_counts.json");
        let data = std::fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str::<Value>(s.trim_start_matches('\u{feff}')).ok());
        let mut counts = json!({});
        if let Some(obj) = data.as_ref().and_then(Value::as_object) {
            for (chat, v) in obj {
                if let Some(entries) = v.as_object() {
                    for (thread, n) in entries {
                        if n.is_u64() {
                            counts[chat][thread] = n.clone();
                        }
                    }
                }
            }
        }
        Self { path, counts }
    }
    pub fn get(&self, chat: &str, thread: &str) -> u64 {
        self.counts[chat][thread].as_u64().unwrap_or(0)
    }
    fn change(&mut self, chat: &str, thread: &str, inc: bool) -> u64 {
        let n = self.get(chat, thread);
        if !thread.is_empty() && (inc || n > 0) {
            let next = if inc { n.saturating_add(1) } else { n - 1 };
            self.counts[chat][thread] = next.into();
            let _ = write_private_json(&self.path, &self.counts);
        }
        n
    }
}
pub struct GoogleChatAdapter {
    config: Value,
    counts: ThreadCountStore,
    seen: HashSet<String>,
    order: VecDeque<String>,
    last: HashMap<String, String>,
    typing: HashMap<(String, String), Option<String>>,
    pub files: OAuthStore,
    pub bot_user_id: Option<String>,
    pub rate_limits: HashMap<String, usize>,
}
pub struct Ingress<'a> {
    pub auth: &'a mut dyn InboundAuth,
    pub api: &'a mut dyn Transport,
    pub oauth: Option<&'a mut dyn OAuthClient>,
    pub admit: &'a mut dyn FnMut(&Value) -> ChatResult<()>,
}
impl GoogleChatAdapter {
    pub fn new(config: Value, home: &Path) -> Result<Self, String> {
        validate_config(&config)?;
        Ok(Self {
            config,
            counts: ThreadCountStore::load(home),
            seen: HashSet::new(),
            order: VecDeque::new(),
            last: HashMap::new(),
            typing: HashMap::new(),
            files: OAuthStore::new(home),
            bot_user_id: None,
            rate_limits: HashMap::new(),
        })
    }
    fn allowed(&self, user: &str) -> bool {
        let all = &self.config["allow_all_users"];
        let users = &self.config["allowed_users"];
        !user.is_empty()
            && (all.as_bool() == Some(true)
                || matches!(
                    text(all).to_ascii_lowercase().as_str(),
                    "1" | "true" | "yes"
                )
                || text(users)
                    .split(',')
                    .any(|s| s.trim().eq_ignore_ascii_case(user))
                || users
                    .as_array()
                    .is_some_and(|a| a.iter().any(|v| text(v).eq_ignore_ascii_case(user))))
    }
    pub fn dispatch_http_event(
        &mut self,
        header: &str,
        envelope: &Value,
        host: &mut Ingress<'_>,
    ) -> ChatResult<Value> {
        verify_http_event_request(&self.config, header, host.auth)?;
        self.dispatch(envelope, host)?;
        Ok(json!({}))
    }
    /// Ok means acknowledge. Authentication and admission errors are returned
    /// to the subscriber, so it can reject or retry without consuming the event.
    pub fn handle_pubsub_message(
        &mut self,
        body: &[u8],
        ce_type: &str,
        host: &mut Ingress<'_>,
    ) -> ChatResult<()> {
        let subscription = text(&self.config["subscription_name"]);
        if subscription.is_empty() {
            return Err(ChatError::Unauthorized);
        }
        host.auth
            .verify_pubsub(subscription, body)
            .map_err(|_| ChatError::Unauthorized)?;
        let Ok(env) = serde_json::from_slice::<Value>(body) else {
            return Ok(());
        };
        let kind = ce_type.to_ascii_lowercase();
        if kind.contains("membership") {
            let member = &env["chat"]["membershipPayload"]["membership"]["member"];
            if kind.contains("created") && member["type"] == "BOT" && self.bot_user_id.is_none() {
                self.bot_user_id = member["name"].as_str().map(str::to_owned);
            }
            return Ok(());
        }
        if kind.contains("widget") || kind.contains("card") {
            return Ok(());
        }
        self.dispatch(&env, host)
    }

    fn dispatch(&mut self, envelope: &Value, host: &mut Ingress<'_>) -> ChatResult<()> {
        let Some(msg) = extract_message_payload(envelope) else {
            return Ok(());
        };
        if text(&msg["sender"]["type"]).eq_ignore_ascii_case("BOT") {
            return Ok(());
        }
        let name = text(&msg["name"]);
        if !name.is_empty() && self.seen.contains(name) {
            return Ok(());
        }
        let chat = text(&msg["space"]["name"]);
        let thread = text(&msg["thread"]["name"]);
        if !valid_chat(chat) || !valid_thread(chat, thread) {
            return Err(ChatError::InvalidResource);
        }
        let sender = &msg["sender"];
        let email = text(&sender["email"]).to_ascii_lowercase();
        let user = first(sender, &["email", "name"]);
        if !self.allowed(user) {
            return Err(ChatError::Forbidden);
        }
        let direct = matches!(
            first(&msg["space"], &["type", "spaceType"])
                .to_ascii_uppercase()
                .as_str(),
            "DM" | "DIRECT_MESSAGE"
        );
        let prev = self.counts.get(chat, thread);
        let route = if direct && prev == 0 { "" } else { thread };
        let mut body = first(&msg, &["argumentText", "text"]).to_owned();
        let slash = &msg["slashCommand"];
        if !body.starts_with('/') && !slash["commandId"].is_null() {
            let id = slash["commandId"]
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| slash["commandId"].to_string());
            if !id.is_empty() {
                body = format!("/cmd_{id} {body}").trim_end().to_owned();
            }
        }
        if body.split_whitespace().next() == Some("/setup-files") {
            let reply = match host.oauth.as_deref_mut() {
                Some(client) => {
                    handle_setup_files_command(&mut self.files, client, &email, direct, &body)
                        .ok_or(ChatError::InvalidPayload)?
                }
                None => "File authorization is unavailable.".into(),
            };
            self.create_message(host.api, chat, attach_thread(json!({"text":reply}), route))?;
        } else {
            let mut urls = vec![];
            let mut types = vec![];
            let mut kind = "text";
            let limit = self.config["max_bytes"]
                .as_u64()
                .or_else(|| text(&self.config["max_bytes"]).parse().ok())
                .unwrap_or(16 * 1024 * 1024);
            for att in msg["attachment"].as_array().into_iter().flatten() {
                let resource = text(&att["attachmentDataRef"]["resourceName"]);
                let uri = text(&att["downloadUri"]);
                if resource.is_empty() && att["source"] == "DRIVE_FILE" {
                    continue;
                }
                let filename = text(&att["name"])
                    .rsplit('/')
                    .next()
                    .filter(|s| !s.is_empty() && !matches!(*s, "." | "..") && !s.contains('\\'))
                    .unwrap_or("attachment");
                let mime = att["contentType"]
                    .as_str()
                    .unwrap_or("application/octet-stream");
                let mut cached = None;
                if !resource.is_empty()
                    && resource.split('/').all(|s| {
                        !s.is_empty()
                            && !matches!(s, "." | "..")
                            && s.bytes()
                                .all(|c| c.is_ascii_alphanumeric() || b"._=-".contains(&c))
                    })
                {
                    cached = host
                        .api
                        .download("media.download", resource, mime, filename, limit as usize)
                        .ok();
                }
                if cached.is_none() && is_google_owned_host(uri) {
                    cached = host
                        .api
                        .download("downloadUri", uri, mime, filename, limit as usize)
                        .ok();
                }
                if let Some(path) = cached.filter(|s| !s.is_empty()) {
                    urls.push(path);
                    types.push(mime);
                    if body.is_empty() && kind == "text" {
                        kind = match mime.split('/').next() {
                            Some("image") => "photo",
                            Some("audio") => "audio",
                            Some("video") => "video",
                            _ => "document",
                        };
                    }
                }
            }
            if slash.as_object().is_some_and(|s| !s.is_empty()) {
                kind = "command";
            }
            let message_id = (!name.is_empty()).then_some(name);
            let event = json!({"text":body,"message_type":kind,"message_id":message_id,"media_urls":urls,"media_types":types,"raw_message":msg,
                "source":{"platform":"google_chat","chat_id":chat,"chat_name":first(&msg["space"],&["displayName","name"]),
                "chat_type":if direct{"dm"}else{"group"},"thread_id":(!route.is_empty()).then_some(route),
                "user_id":user,"user_name":first(sender,&["displayName","email","name"]),"user_id_alt":sender["name"],"message_id":message_id}});
            (host.admit)(&event)?;
        }
        // Commit deduplication and DM side-thread state only after admission.
        self.counts.change(chat, thread, true);
        if !route.is_empty() {
            self.last.insert(chat.into(), route.into());
        } else if direct {
            self.last.remove(chat);
        }
        if !name.is_empty() {
            self.seen.insert(name.into());
            self.order.push_back(name.into());
            if self.order.len() > 4096 {
                if let Some(old) = self.order.pop_front() {
                    self.seen.remove(&old);
                }
            }
        }
        Ok(())
    }

    fn resolve_thread(
        &self,
        chat: &str,
        reply_to: Option<&str>,
        meta: &Value,
    ) -> ChatResult<String> {
        let mut thread = first(meta, &["thread_id", "thread_name", "thread_ts"]);
        if thread.is_empty() {
            thread = reply_to
                .filter(|s| s.contains("/threads/") && !s.contains("/messages/"))
                .unwrap_or_default();
        }
        if thread.is_empty() && text(&meta["job_id"]).is_empty() {
            thread = self.last.get(chat).map(String::as_str).unwrap_or_default();
        }
        if !valid_chat(chat) || !valid_thread(chat, thread) {
            return Err(ChatError::InvalidResource);
        }
        Ok(thread.to_owned())
    }
    fn create_message(
        &mut self,
        api: &mut dyn Transport,
        chat: &str,
        body: Value,
    ) -> ChatResult<Value> {
        if !valid_chat(chat) || !valid_thread(chat, text(&body["thread"]["name"])) {
            return Err(ChatError::InvalidResource);
        }
        let params = create_kwargs(chat, body);
        let mut attempts = 0;
        loop {
            attempts += 1;
            match api.call("messages.create", &params) {
                Ok(response) => {
                    let thread = text(&response["thread"]["name"]);
                    if valid_thread(chat, thread) {
                        self.counts.change(chat, thread, true);
                    }
                    return Ok(response);
                }
                Err(e) if e.retryable() && attempts < 3 => {
                    api.wait(Duration::from_secs(1 << (attempts - 1)))
                }
                Err(e) => {
                    if e == ChatError::Http(429) {
                        *self.rate_limits.entry(chat.into()).or_default() += 1;
                    }
                    return Err(e);
                }
            }
        }
    }
    pub fn send(
        &mut self,
        api: &mut dyn Transport,
        chat: &str,
        content: &str,
        reply_to: Option<&str>,
        meta: &Value,
    ) -> ChatResult<Value> {
        let thread = self.resolve_thread(chat, reply_to, meta)?;
        let chunks = chunk_text(&format_message(content));
        if chunks.is_empty() {
            return Err(ChatError::InvalidPayload);
        }
        let key = (chat.to_owned(), thread.clone());
        let mut last = Value::Null;
        for (i, part) in chunks.into_iter().enumerate() {
            if i == 0 {
                if let Some(Some(id)) = self.typing.get(&key) {
                    match self.edit_message(api, chat, id, &part) {
                        Ok(result) => {
                            self.typing.insert(key.clone(), None);
                            last = result;
                            continue;
                        }
                        Err(ChatError::NotFound | ChatError::Http(404)) => {
                            self.typing.remove(&key);
                        }
                        Err(err) => return Err(err),
                    }
                }
            }
            last = self.create_message(api, chat, attach_thread(json!({"text":part}), &thread))?;
        }
        Ok(last)
    }
    pub fn send_card(
        &mut self,
        api: &mut dyn Transport,
        chat: &str,
        card: &Value,
        meta: &Value,
    ) -> ChatResult<Value> {
        let thread = self.resolve_thread(chat, None, meta)?;
        self.create_message(api, chat, attach_thread(json!({"cardsV2":[card]}), &thread))
    }
    pub fn send_clarify(
        &mut self,
        api: &mut dyn Transport,
        chat: &str,
        question: &str,
        choices: &[String],
        id: &str,
        meta: &Value,
    ) -> ChatResult<Value> {
        if choices.is_empty() {
            return self.send(api, chat, question, None, meta);
        }
        let clean = choices
            .iter()
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>();
        let numbered = clean.iter().any(|s| s.chars().count() > 48);
        let mut prompt = question.to_owned();
        let mut buttons = vec![];
        for (i, choice) in clean.iter().enumerate() {
            let label = if numbered {
                prompt.push_str(&format!(
                    "\n{}. {}",
                    i + 1,
                    choice
                        .replace('&', "&amp;")
                        .replace('<', "&lt;")
                        .replace('>', "&gt;")
                ));
                (i + 1).to_string()
            } else {
                choice.to_string()
            };
            buttons.push(json!({"text":label,"action":"amateras_clarify","parameters":{"clarify_id":id,"choice":choice}}));
        }
        buttons.push(json!({"text":"Other","action":"amateras_clarify","parameters":{"clarify_id":id,"choice":"__other__"}}));
        let card=card_spec_to_cards_v2(&json!({"card_id":format!("clarify-{id}"),"header":{"title":"Clarification"},
            "sections":[{"widgets":[{"type":"text","text":prompt},{"type":"buttons","buttons":buttons}]}]})).map_err(|_|ChatError::InvalidPayload)?;
        match self.send_card(api, chat, &card, meta) {
            Err(ChatError::Http(400)) => self.send(
                api,
                chat,
                &format!("{question}\n{}", clean.join("\n")),
                None,
                meta,
            ),
            result => result,
        }
    }
    pub fn edit_message(
        &self,
        api: &mut dyn Transport,
        chat: &str,
        id: &str,
        content: &str,
    ) -> ChatResult<Value> {
        if !valid_message(chat, id) {
            return Err(ChatError::InvalidResource);
        }
        let value = if content.chars().count() > MAX_TEXT_LENGTH {
            content
                .chars()
                .take(MAX_TEXT_LENGTH - 1)
                .collect::<String>()
                + "…"
        } else {
            content.into()
        };
        api.call(
            "messages.patch",
            &json!({"name":id,"updateMask":"text","body":{"text":value}}),
        )
    }
    pub fn delete_message(&self, api: &mut dyn Transport, chat: &str, id: &str) -> ChatResult<()> {
        if !valid_message(chat, id) {
            return Err(ChatError::InvalidResource);
        }
        api.call("messages.delete", &json!({"name":id})).map(drop)
    }
    pub fn send_typing(
        &mut self,
        api: &mut dyn Transport,
        chat: &str,
        meta: &Value,
    ) -> ChatResult<()> {
        let thread = self.resolve_thread(chat, None, meta)?;
        let key = (chat.to_owned(), thread.clone());
        if self.typing.contains_key(&key) {
            return Ok(());
        }
        let label = self.config["typing_status_text"]
            .as_str()
            .unwrap_or("Amateras is thinking…");
        let body = attach_thread(json!({"text":label}), &thread);
        let response = self.create_message(api, chat, body)?;
        let id = text(&response["name"]);
        if !valid_message(chat, id) {
            return Err(ChatError::InvalidPayload);
        }
        self.typing.insert(key, Some(id.into()));
        Ok(())
    }
    pub fn stop_typing(
        &mut self,
        api: &mut dyn Transport,
        chat: &str,
        meta: &Value,
        cancelled: bool,
    ) -> ChatResult<()> {
        let thread = self.resolve_thread(chat, None, meta)?;
        if let Some(Some(id)) = self.typing.remove(&(chat.into(), thread)) {
            if self.delete_message(api, chat, &id).is_err() {
                self.edit_message(
                    api,
                    chat,
                    &id,
                    if cancelled {
                        "Interrupted."
                    } else {
                        "No reply."
                    },
                )?;
            }
        }
        Ok(())
    }
    pub fn get_chat_info(&self, api: &mut dyn Transport, chat: &str) -> ChatResult<Value> {
        if !valid_chat(chat) {
            return Err(ChatError::InvalidResource);
        }
        let info = api.call("spaces.get", &json!({"name":chat}))?;
        let dm = matches!(
            first(&info, &["spaceType", "type"])
                .to_ascii_uppercase()
                .as_str(),
            "DM" | "DIRECT_MESSAGE"
        );
        Ok(
            json!({"chat_id":chat,"type":if dm{"dm"}else{"group"},"name":info["displayName"].as_str().unwrap_or(chat)}),
        )
    }
    pub fn send_file(
        &mut self,
        api: &mut dyn Transport,
        client: &mut dyn OAuthClient,
        file: FileReply<'_>,
    ) -> ChatResult<Value> {
        if !self.allowed(file.email) {
            return Err(ChatError::Forbidden);
        }
        if file.filename.is_empty()
            || file.filename.contains(['/', '\\'])
            || file.filename.chars().any(char::is_control)
        {
            return Err(ChatError::InvalidPayload);
        }
        let thread = self.resolve_thread(file.chat, None, file.metadata)?;
        let grant = self
            .files
            .load_user_credentials(file.email, client)
            .map_err(|_| ChatError::Unauthorized)?;
        let upload = api.upload(&grant, file.chat, file.filename, file.mime, file.bytes)?;
        let reference = &upload["attachmentDataRef"];
        if !reference.is_object() {
            return Err(ChatError::InvalidPayload);
        }
        let mut body = attach_thread(
            json!({"attachment":[{"attachmentDataRef":reference}]}),
            &thread,
        );
        if !file.caption.is_empty() {
            body["text"] = file.caption.into();
        }
        let response = api.create_as_user(&grant, &create_kwargs(file.chat, body))?;
        let thread = text(&response["thread"]["name"]);
        if valid_thread(file.chat, thread) {
            self.counts.change(file.chat, thread, true);
        }
        Ok(response)
    }
}
/// Email must come from the admitted turn, never from tool arguments.
pub struct FileReply<'a> {
    pub email: &'a str,
    pub chat: &'a str,
    pub filename: &'a str,
    pub mime: &'a str,
    pub caption: &'a str,
    pub bytes: &'a [u8],
    pub metadata: &'a Value,
}
pub fn standalone_send(
    api: &mut dyn Transport,
    chat: &str,
    message: &str,
    thread: Option<&str>,
) -> ChatResult<Value> {
    let thread = thread.unwrap_or_default();
    if !valid_chat(chat) || !valid_thread(chat, thread) {
        return Err(ChatError::InvalidResource);
    }
    let response = api.call(
        "messages.create",
        &create_kwargs(chat, attach_thread(json!({"text":message}), thread)),
    )?;
    Ok(json!({"success":true,"message_id":response["name"]}))
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[
        Input::new("GOOGLE_APPLICATION_CREDENTIALS", InputType::Text, None),
        Input::new("GOOGLE_CHAT_SERVICE_ACCOUNT_JSON", InputType::Text, None),
    ]
};

pub const ORDERED_TRANSPORT_ERROR_PHRASES: &[&str] =
    &["timeout", "timed out", "broken pipe", "remote disconnected"];

crate::native::patterns::compiled!(
    SUBSCRIPTION_PATH_PATTERN,
    r#"^projects/(?P<project>[^/]+)/subscriptions/(?P<sub>[^/]+)$"#
);

crate::native::patterns::compiled!(
    GCHAT_CHAT_ID_PATTERN,
    r#"\A(?:^(?:spaces|users)/[A-Za-z0-9_-]+$)"#
);

crate::native::patterns::compiled!(
    GCHAT_THREAD_ID_PATTERN,
    r#"^spaces/[A-Za-z0-9_-]+/threads/[A-Za-z0-9_-]+$"#
);

crate::native::inputs::fields! {
    Body {
        thread || {},
    }
    Extra {
        bootstrap_spaces,
        debug_raw,
        http_events_url,
        project_id,
        service_account_json,
        subscription_name,
    }
    Kwargs {
        metadata,
    }
    Metadata {
        job_id,
    }
    Msg {
        argument_text ["argumentText"],
        attachment || [],
        sender || {},
        slash_command ["slashCommand"] || {},
        space || {},
        text || "",
        thread || {},
    }
    Payload {
        name,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Info {
        display_name ["displayName"],
        space_type ["spaceType"],
        type_field ["type"] || "",
    }
    Resp {
        name,
        thread || {},
    }
}

pub const GOOGLE_ID_TOKEN_CERTS_TTL_SECONDS: usize = 300;
pub const RATE_LIMIT_WARN_THRESHOLD: usize = 5;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Envelope {
        chat || {},
        event_type => "MESSAGE",
        message,
        message_name => "",
        sender_display_name,
        sender_email || "",
        sender_type || "HUMAN",
        space,
        space_name => "",
        space_type => "SPACE",
        text => "",
        thread_name,
        type_field ["type"] => "",
    }
}

crate::native::inputs::required! {
    Body {
        cards_v2 ["cardsV2"],
    }
    Card {
        card,
    }
    Envelope {
        message,
        thread_name,
    }
    Extra {
        service_account_json,
    }
    Member {
        member,
        name,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    CeType {
        created ["created"],
        widget ["widget"],
    }
    Envelope {
        event_type ["event_type"],
        sender_email ["sender_email"],
    }
    Text {
        connection ["connection"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Info {
        spacetype_or_type ["spaceType", "type"],
    }
    Msg {
        argumenttext_or_text ["argumentText", "text"],
    }
    Space {
        displayname_or_name ["displayName", "name"],
        type_or_spacetype ["type", "spaceType"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Attachment {
        attachment_data_ref ["attachmentDataRef"] || {},
        content_type ["contentType"] || "",
        download_uri ["downloadUri"] || "",
        name || "",
        source || "",
    }
    Claims {
        email || "",
    }
    Member {
        member => {},
        name,
        type_field ["type"],
    }
    Members {
        memberships => [],
    }
    Mpl {
        membership || {},
        space || {},
    }
    MsgPayloadWrapper {
        message || {},
        space,
    }
    Sender {
        display_name ["displayName"],
        email || "",
        name || "",
    }
    Slash {
        command_id ["commandId"] || "",
    }
    Space {
        display_name ["displayName"],
        name || "",
        space_type ["spaceType"] || "",
        type_field ["type"],
    }
    UploadResp {
        attachment_data_ref ["attachmentDataRef"],
    }
}

crate::native::inputs::assign! {
    Body {
        set_thread ["thread"],
    }
    Kwargs {
        set_message_reply_option ["messageReplyOption"] => "REPLY_MESSAGE_FALLBACK_TO_NEW_THREAD",
    }
    Msg {
        set_thread ["thread"],
    }
}

crate::native::inputs::checks! {
    Envelope {
        has_thread_name ["thread_name"] truthy,
    }
    Extra {
        has_debug_raw ["debug_raw"] truthy,
    }
    Member {
        has_name ["name"] truthy,
        type_is_bot ["type"] eq => "BOT",
    }
}

crate::native::inputs::normalized! {
    Claims {
        email_strip_lower ["email"] trim_lower true true => "",
    }
    Envelope {
        sender_email_strip ["sender_email"] trim false true => "",
        sender_type_strip_upper ["sender_type"] trim_upper true true => "HUMAN",
    }
    Info {
        type_field_upper ["type"] upper false true => "",
    }
    Msg {
        text_strip ["text"] trim false true => "",
    }
    Space {
        space_type_upper ["spaceType"] upper false true => "",
    }
}
