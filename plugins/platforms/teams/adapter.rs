//! Microsoft Teams Bot Framework adapter. All credentials, I/O and JWT verification are host supplied.
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::time::{Duration, Instant};

pub const MAX_BODY_BYTES: usize = 1_048_576;
pub const MAX_MESSAGE_LENGTH: usize = 28_000;
pub const MAX_PENDING: usize = 4;
pub const BODY_TIMEOUT: Duration = Duration::from_secs(10);
pub const WEBHOOK_PATH: &str = "/api/messages";
const DEFAULT_URL: &str = "https://smba.trafficmanager.net/teams/";
const CARD: &str = "application/vnd.microsoft.card.adaptive";

pub fn register() -> Value {
    json!({"name":"teams","label":"Microsoft Teams","emoji":"💼",
        "dashboard_description":"Connect Amateras to Microsoft Teams via the Bot Framework.",
        "required_env":["TEAMS_CLIENT_ID","TEAMS_CLIENT_SECRET","TEAMS_TENANT_ID"],
        "cron_deliver_env_var":"TEAMS_HOME_CHANNEL","allowed_users_env":"TEAMS_ALLOWED_USERS",
        "allow_all_env":"TEAMS_ALLOW_ALL_USERS","max_message_length":MAX_MESSAGE_LENGTH,
        "allow_update_command":true,
        "platform_hint":"Use bold, italic and inline code. Avoid complex tables and raw HTML."})
}

pub(super) fn text(value: &Value) -> Option<&str> {
    value.as_str().map(str::trim).filter(|s| !s.is_empty())
}

pub(super) fn https_host(url: &str) -> Option<&str> {
    if url
        .chars()
        .any(|c| c.is_control() || c.is_whitespace() || c == '\\')
    {
        return None;
    }
    let authority = url
        .strip_prefix("https://")?
        .split(['/', '?', '#'])
        .next()?;
    let host = authority.strip_suffix(":443").unwrap_or(authority);
    (!host.is_empty()
        && host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".-".contains(&b)))
    .then_some(host)
}

pub fn is_botframework_attachment_url(url: &str) -> bool {
    https_host(url).is_some_and(|h| {
        h.eq_ignore_ascii_case("smba.trafficmanager.net")
            || h.eq_ignore_ascii_case("smba.infra.gov.teams.microsoft.us")
    })
}

pub fn validate_teams_service_url(url: &str) -> Option<String> {
    (is_botframework_attachment_url(url)
        && !url.contains(['?', '#', '%'])
        && !url.split('/').any(|s| matches!(s, "." | "..")))
    .then(|| format!("{}/", url.trim_end_matches('/')))
}

fn valid_id(id: &str) -> bool {
    !matches!(id, "" | "." | "..")
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b":@-_.".contains(&b))
}

fn valid_chat(id: &str) -> bool {
    match id.split_once(";messageid=") {
        Some((chat, msg)) => valid_id(chat) && valid_id(msg),
        None => valid_id(id),
    }
}

pub struct Config {
    client_id: String,
    client_secret: String,
    tenant_id: String,
    service_url: String,
    pub host: Option<String>,
    pub port: u16,
    pub home_channel: Option<String>,
    pub require_mention: bool,
    allowed_users: Vec<String>,
    allow_all: bool,
}

impl Config {
    pub fn from_sources(platform: &Value, env: &Value) -> Result<Self, String> {
        let get = |key: &str| {
            let var = format!("TEAMS_{}", key.to_ascii_uppercase());
            let extra = &platform["extra"][key];
            let value = if extra.is_null() || extra.as_str().is_some_and(|s| s.trim().is_empty()) {
                &env[var.as_str()]
            } else {
                extra
            };
            match value {
                Value::String(s) => s.trim().to_owned(),
                Value::Number(_) | Value::Bool(_) => value.to_string(),
                _ => String::new(),
            }
        };
        let (client_id, client_secret, tenant_id) =
            (get("client_id"), get("client_secret"), get("tenant_id"));
        if !valid_id(&tenant_id) || !valid_id(&client_id) || client_secret.is_empty() {
            return Err("Missing or invalid Teams credentials".into());
        }
        let raw = get("service_url");
        let service_url =
            validate_teams_service_url(if raw.is_empty() { DEFAULT_URL } else { &raw })
                .ok_or("Untrusted Teams service URL")?;
        let host = get("host");
        let home = text(&platform["home_channel"]["chat_id"])
            .map(str::to_owned)
            .unwrap_or_else(|| get("home_channel"));
        Ok(Self {
            client_id,
            client_secret,
            tenant_id,
            service_url,
            port: get("port")
                .parse::<u16>()
                .ok()
                .filter(|&port| port > 0)
                .unwrap_or(3978),
            host: (!host.is_empty()).then_some(host),
            home_channel: (!home.is_empty()).then_some(home),
            require_mention: !matches!(
                get("require_mention").to_ascii_lowercase().as_str(),
                "" | "false" | "0" | "off" | "no"
            ),
            allowed_users: get("allowed_users")
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .collect(),
            allow_all: matches!(
                get("allow_all_users").to_ascii_lowercase().as_str(),
                "1" | "true" | "yes"
            ),
        })
    }

    pub fn allows(&self, id: &str) -> bool {
        !id.is_empty() && (self.allow_all || self.allowed_users.iter().any(|s| s == "*" || s == id))
    }
}

pub fn validate_config(platform: &Value, env: &Value) -> bool {
    Config::from_sources(platform, env).is_ok()
}

pub fn is_connected(platform: &Value, env: &Value) -> bool {
    validate_config(platform, env)
}

pub fn env_enablement(env: &Value) -> Option<Config> {
    Config::from_sources(&Value::Null, env).ok()
}

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    Unauthorized,
    InvalidRequest,
    Transport,
    UnsupportedReply,
    Busy(u64),
    Timeout,
    TooLarge,
    NotFound,
    Forbidden,
}

impl Error {
    pub fn status(&self) -> u16 {
        match self {
            Self::Unauthorized => 401,
            Self::Forbidden => 403,
            Self::InvalidRequest => 400,
            Self::Busy(_) => 503,
            Self::Timeout => 408,
            Self::TooLarge => 413,
            Self::NotFound => 404,
            Self::Transport | Self::UnsupportedReply => 502,
        }
    }
}

/// Implementations must enforce HTTPS, disable redirects, and reject all non-2xx responses.
/// Never log tokens, signed URLs, or OAuth form data.
pub trait Transport {
    fn oauth(&mut self, url: &str, form: &Value, timeout_secs: u64) -> Result<Value, Error>;
    fn post_activity(
        &mut self,
        url: &str,
        bearer: &str,
        body: &Value,
        timeout_secs: u64,
    ) -> Result<Value, Error>;
    /// Only cache after enforcing SSRF/DNS, size, filename and content restrictions.
    fn cache_attachment(
        &mut self,
        url: &str,
        bearer: Option<&str>,
        mime: &str,
        name: &str,
        timeout_secs: u64,
    ) -> Result<String, Error>;
}

pub struct LookupBudget(VecDeque<Instant>);
impl LookupBudget {
    /// Call before each remote signing-key lookup, including cache misses.
    pub fn reserve(&mut self) -> Result<(), Error> {
        while self
            .0
            .front()
            .is_some_and(|t| t.elapsed() >= Duration::from_secs(10))
        {
            self.0.pop_front();
        }
        if self.0.len() >= 3 {
            return Err(Error::Busy(
                10u64.saturating_sub(self.0[0].elapsed().as_secs()).max(1),
            ));
        }
        self.0.push_back(Instant::now());
        Ok(())
    }
}

pub trait Verifier {
    /// Require a valid RS256 signature from trusted Microsoft keys, issuer, audience, expiry,
    /// not-before, tenant and service URL binding. Return verified JOSE header and claims.
    /// Reject missing keys or unavailable verification. Reserve budget before each remote lookup.
    fn verify(
        &mut self,
        jwt: &str,
        app: &str,
        tenant: &str,
        service: &str,
        budget: &mut LookupBudget,
    ) -> Result<(Value, Value), Error>;
}

pub trait ApprovalResolver {
    /// Check the live pending request and actor's permissions, then consume the request atomically.
    fn resolve(
        &mut self,
        session: &str,
        request: &str,
        actor: &str,
        choice: &str,
    ) -> Result<bool, Error>;
}

struct Prompt {
    chat: String,
    session: String,
    request: String,
    nonce: String,
    preview: Value,
    always: bool,
}

#[derive(Debug)]
pub enum Received {
    Ignored,
    Message(Value),
    Response(Value),
}

pub struct TeamsAdapter {
    config: Config,
    token: Option<(String, Instant, u64)>,
    sent: VecDeque<String>,
    seen: VecDeque<String>,
    services: VecDeque<(String, String)>,
    prompts: VecDeque<Prompt>,
    budget: LookupBudget,
}

fn remember<T>(items: &mut VecDeque<T>, value: T, capacity: usize) {
    if items.len() >= capacity {
        items.pop_front();
    }
    items.push_back(value);
}

impl TeamsAdapter {
    pub fn new(config: Config) -> Self {
        Self {
            config,
            token: None,
            sent: VecDeque::new(),
            seen: VecDeque::new(),
            services: VecDeque::new(),
            prompts: VecDeque::new(),
            budget: LookupBudget(VecDeque::new()),
        }
    }

    fn token(&mut self, io: &mut dyn Transport) -> Result<String, Error> {
        if let Some((token, issued, ttl)) = &self.token {
            if issued.elapsed().as_secs().saturating_add(300) < *ttl {
                return Ok(token.clone());
            }
        }
        let url = format!(
            "https://login.microsoftonline.com/{}/oauth2/v2.0/token",
            self.config.tenant_id
        );
        let form = json!({"grant_type":"client_credentials","client_id":self.config.client_id,
            "client_secret":self.config.client_secret,"scope":"https://api.botframework.com/.default"});
        let issued = Instant::now();
        let response = io.oauth(&url, &form, 15)?;
        let token = text(&response["access_token"]).ok_or(Error::Unauthorized)?;
        let ttl = response["expires_in"]
            .as_u64()
            .or_else(|| text(&response["expires_in"])?.parse().ok())
            .unwrap_or(3600);
        if ttl == 0 || token.chars().any(|c| c.is_control() || c.is_whitespace()) {
            return Err(Error::Unauthorized);
        }
        self.token = Some((token.into(), issued, ttl));
        Ok(token.into())
    }

    fn post(
        &mut self,
        io: &mut dyn Transport,
        chat: &str,
        body: &Value,
        reply: Option<&str>,
    ) -> Result<Value, Error> {
        if !valid_chat(chat) {
            return Err(Error::InvalidRequest);
        }
        let token = self.token(io)?;
        let base = self
            .services
            .iter()
            .rev()
            .find(|(id, _)| id == chat)
            .map(|(_, s)| s)
            .unwrap_or(&self.config.service_url);
        let url = format!("{base}v3/conversations/{chat}/activities");
        let result = match reply
            .filter(|s| !s.is_empty() && *s != "0" && s.bytes().all(|b| b.is_ascii_digit()))
        {
            Some(id) => match io.post_activity(&format!("{url}/{id}"), &token, body, 15) {
                Err(Error::UnsupportedReply) => io.post_activity(&url, &token, body, 15),
                other => other,
            },
            None => io.post_activity(&url, &token, body, 15),
        };
        if matches!(result, Err(Error::Unauthorized)) {
            self.token = None;
        }
        let response = result?;
        if let Some(id) = text(&response["id"]) {
            remember(&mut self.sent, format!("{chat}/{id}"), 500);
        }
        Ok(response)
    }

    pub fn send(
        &mut self,
        io: &mut dyn Transport,
        chat: &str,
        content: &str,
        reply: Option<&str>,
    ) -> Result<Value, Error> {
        let mut remaining = content;
        loop {
            let cut = remaining
                .char_indices()
                .nth(MAX_MESSAGE_LENGTH)
                .map(|(i, _)| i)
                .unwrap_or(remaining.len());
            let (chunk, tail) = remaining.split_at(cut);
            let result = self.post(
                io,
                chat,
                &json!({"type":"message","text":chunk,"textFormat":"markdown"}),
                reply,
            )?;
            if tail.is_empty() {
                return Ok(json!({"success":true,"message_id":result["id"]}));
            }
            remaining = tail;
        }
    }

    pub fn send_typing(&mut self, io: &mut dyn Transport, chat: &str) -> Result<(), Error> {
        self.post(io, chat, &json!({"type":"typing"}), None)
            .map(|_| ())
    }

    pub fn send_media(
        &mut self,
        io: &mut dyn Transport,
        chat: &str,
        media: Media<'_>,
        caption: &str,
    ) -> Result<Value, Error> {
        let url = match media.source {
            Source::Https(url) if https_host(url).is_some() => url.to_owned(),
            Source::Bytes(bytes)
                if media
                    .mime
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-./+".contains(&b)) =>
            {
                format!("data:{};base64,{}", media.mime, base64(bytes))
            }
            _ => return Err(Error::InvalidRequest),
        };
        let attachment = json!({"contentType":media.mime,"contentUrl":url,"name":media.name});
        self.post(
            io,
            chat,
            &json!({"type":"message","text":caption,"attachments":[attachment]}),
            None,
        )
    }

    /// nonce must be a fresh unpredictable identifier generated by the gateway.
    pub fn send_exec_approval_prompt(
        &mut self,
        io: &mut dyn Transport,
        chat: &str,
        prompt: &Value,
        nonce: &str,
    ) -> Result<Value, Error> {
        let session = text(&prompt["session_key"]).ok_or(Error::InvalidRequest)?;
        let request = text(&prompt["request_id"]).ok_or(Error::InvalidRequest)?;
        if nonce.is_empty() || self.prompts.iter().any(|p| p.nonce == nonce) {
            return Err(Error::InvalidRequest);
        }
        let cmd: String = text(&prompt["command"])
            .unwrap_or("")
            .chars()
            .take(2000)
            .collect();
        let always = prompt["allow_always"].as_bool().unwrap_or(false);
        let preview = json!([
            {"type":"TextBlock","weight":"Bolder","wrap":true,"text":text(&prompt["description"]).unwrap_or("Approval required")},
            {"type":"TextBlock","fontType":"Monospace","wrap":true,"text":cmd}
        ]);
        let actions = [
            ("approve_once","Allow once","positive"), ("approve_session","Allow for session","default"),
            ("approve_always","Always allow","default"), ("deny","Deny","destructive"),
        ].into_iter().filter(|(action,_,_)| always || *action != "approve_always")
        .map(|(action,title,style)| json!({
            "type":"Action.Execute","verb":"amateras_approve","title":title,"style":style,
            "data":{"amateras_action":action,"session_key":session,"request_id":request,"prompt_id":nonce}
        })).collect::<Vec<_>>();
        let card = json!({"type":"AdaptiveCard","version":"1.4","body":preview,"actions":actions});
        let result = self.post(
            io,
            chat,
            &json!({"type":"message","attachments":[{"contentType":CARD,"content":card}]}),
            None,
        )?;
        remember(
            &mut self.prompts,
            Prompt {
                chat: chat.into(),
                session: session.into(),
                request: request.into(),
                nonce: nonce.into(),
                preview,
                always,
            },
            256,
        );
        Ok(result)
    }

    fn invoke(
        &mut self,
        resolver: &mut dyn ApprovalResolver,
        activity: &Value,
        chat: &str,
        actor: &str,
    ) -> Result<Received, Error> {
        let action = &activity["value"]["action"];
        if text(&activity["name"]) != Some("adaptiveCard/action")
            || text(&action["verb"]) != Some("amateras_approve")
        {
            return Err(Error::InvalidRequest);
        }
        let data = &action["data"];
        let Some(index) = self.prompts.iter().position(|p| {
            p.chat == chat
                && text(&data["prompt_id"]) == Some(p.nonce.as_str())
                && text(&data["session_key"]) == Some(p.session.as_str())
                && text(&data["request_id"]) == Some(p.request.as_str())
        }) else {
            return Ok(Received::Response(
                json!({"statusCode":200,"type":"application/vnd.microsoft.activity.message",
                "value":"Approval expired"}),
            ));
        };
        let p = &self.prompts[index];
        let choice = match text(&data["amateras_action"]) {
            Some("approve_once") => "once",
            Some("approve_session") => "session",
            Some("approve_always") if p.always => "always",
            Some("deny") => "deny",
            _ => return Err(Error::Forbidden),
        };
        let ok = resolver.resolve(&p.session, &p.request, actor, choice)?;
        let mut body = p.preview.as_array().cloned().unwrap_or_default();
        self.prompts.remove(index);
        let status = if ok {
            format!("Decision: {choice}")
        } else {
            "Approval expired".into()
        };
        body.push(json!({"type":"TextBlock","text":status,"wrap":true}));
        Ok(Received::Response(
            json!({"statusCode":200,"type":CARD,"value":{"type":"AdaptiveCard","version":"1.4","body":body}}),
        ))
    }

    /// The listener limits pending requests to MAX_PENDING and enforces the size and time limits
    /// while reading. Validation on this adapter is serialized through exclusive access.
    pub fn receive(
        &mut self,
        req: Webhook<'_>,
        verifier: &mut dyn Verifier,
        io: &mut dyn Transport,
        resolver: &mut dyn ApprovalResolver,
    ) -> Result<Received, Error> {
        if req.method == "GET" && req.path == "/health" {
            return Ok(Received::Response(json!({"status":"ok"})));
        }
        if req.method != "POST" || req.path != WEBHOOK_PATH {
            return Err(Error::NotFound);
        }
        let jwt = req
            .authorization
            .strip_prefix("Bearer ")
            .filter(|s| !s.is_empty() && !s.contains(char::is_whitespace))
            .ok_or(Error::Unauthorized)?;
        if req.body.len() > MAX_BODY_BYTES {
            return Err(Error::TooLarge);
        }
        if req.elapsed > BODY_TIMEOUT {
            return Err(Error::Timeout);
        }
        let a: Value = serde_json::from_slice(req.body).map_err(|_| Error::InvalidRequest)?;
        let raw_service = text(&a["serviceUrl"]).ok_or(Error::Unauthorized)?;
        let service = validate_teams_service_url(raw_service).ok_or(Error::Unauthorized)?;
        let app_id = self.config.client_id.clone();
        let app = app_id.as_str();
        let tenant_id = self.config.tenant_id.clone();
        let tenant = tenant_id.as_str();
        let (header, claims) = verifier
            .verify(jwt, app, tenant, raw_service, &mut self.budget)
            .map_err(|e| match e {
                Error::Busy(_) => e,
                _ => Error::Unauthorized,
            })?;
        let audiences = [
            app.to_string(),
            format!("api://{app}"),
            format!("api://botid-{app}"),
        ];
        let aud_ok = |v: &Value| {
            v.as_str()
                .is_some_and(|s| audiences.iter().any(|id| id == s))
        };
        let audience = &claims["aud"];
        let issuer = claims["iss"].as_str().ok_or(Error::Unauthorized)?;
        let tid = claims["tid"].as_str();
        let entra = tid == Some(tenant)
            && tenant.len() == 36
            && tenant.bytes().enumerate().all(|(i, b)| {
                if matches!(i, 8 | 13 | 18 | 23) {
                    b == b'-'
                } else {
                    b.is_ascii_hexdigit()
                }
            })
            && (issuer == format!("https://login.microsoftonline.com/{tenant}/v2.0")
                || issuer == format!("https://sts.windows.net/{tenant}/"));
        let conv = &a["conversation"];
        if header["alg"].as_str() != Some("RS256")
            || text(&header["kid"]).is_none()
            || !(aud_ok(audience)
                || audience
                    .as_array()
                    .is_some_and(|ids| ids.iter().any(aud_ok)))
            || !(issuer == "https://api.botframework.com" || entra)
            || tid.is_some_and(|id| id != tenant)
            || [&conv["tenantId"], &a["channelData"]["tenant"]["id"]]
                .iter()
                .any(|v| !v.is_null() && v.as_str() != Some(tenant))
            || a["channelId"].as_str() != Some("msteams")
        {
            return Err(Error::Unauthorized);
        }
        let kind = text(&a["type"]);
        if !matches!(kind, Some("message" | "invoke")) {
            return Ok(Received::Ignored);
        }
        let chat = text(&conv["id"])
            .filter(|s| valid_chat(s))
            .ok_or(Error::InvalidRequest)?;
        let sender = &a["from"];
        let recipient = text(&a["recipient"]["id"]);
        let is_bot = |id: &str| {
            [Some(app), recipient]
                .into_iter()
                .flatten()
                .any(|bot| id == bot || id.strip_prefix("28:") == Some(bot))
        };
        if text(&sender["id"]).is_some_and(is_bot) {
            return Ok(Received::Ignored);
        }
        let actor = text(&sender["aadObjectId"])
            .or_else(|| text(&sender["id"]))
            .ok_or(Error::Forbidden)?;
        if !self.config.allows(actor) {
            return Err(Error::Forbidden);
        }
        if kind == Some("invoke") {
            return self.invoke(resolver, &a, chat, actor);
        }
        let id = text(&a["id"]).ok_or(Error::InvalidRequest)?;
        let key = format!("{chat}/{id}");
        if self.seen.contains(&key) {
            return Ok(Received::Ignored);
        }
        let chat_type = match text(&conv["conversationType"]) {
            Some("personal") => "dm",
            Some("channel") => "channel",
            _ => "group",
        };
        let raw = text(&a["text"]).unwrap_or("");
        if self.config.require_mention && chat_type != "dm" {
            let mut mentions = a["entities"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|e| text(&e["type"]) == Some("mention"))
                .peekable();
            let addressed = if mentions.peek().is_none() {
                raw.contains("<at>")
            } else {
                mentions.any(|m| text(&m["mentioned"]["id"]).is_some_and(is_bot))
            };
            let reply = text(&a["replyToId"])
                .is_some_and(|msg| self.sent.contains(&format!("{chat}/{msg}")));
            if !addressed && !reply {
                return Ok(Received::Ignored);
            }
        }
        let content = strip_mentions(raw);
        let mut urls = Vec::new();
        let mut types = Vec::new();
        let mut priority = 0;
        for attachment in a["attachments"].as_array().into_iter().flatten() {
            let mime = text(&attachment["contentType"]).unwrap_or("application/octet-stream");
            if mime.starts_with("application/vnd.microsoft.card") {
                continue;
            }
            let file = mime == "application/vnd.microsoft.teams.file.download.info";
            let url = if file {
                text(&attachment["content"]["downloadUrl"])
            } else {
                text(&attachment["contentUrl"])
            };
            let Some(url) = url.filter(|u| https_host(u).is_some()) else {
                continue;
            };
            let name = text(&attachment["name"]).unwrap_or("attachment");
            let mime = if file {
                file_type(text(&attachment["content"]["fileType"]).unwrap_or(""))
            } else {
                mime
            };
            let token = if is_botframework_attachment_url(url) {
                Some(self.token(io)?)
            } else {
                None
            };
            let path = match io.cache_attachment(url, token.as_deref(), mime, name, 30) {
                Ok(path) if !path.is_empty() => path,
                Err(Error::Unauthorized) => return Err(Error::Unauthorized),
                _ => continue,
            };
            priority = priority.max(match mime.split('/').next() {
                Some("image") => 3,
                Some("video") => 2,
                Some("audio") => 1,
                _ => 4,
            });
            urls.push(path);
            types.push(mime);
        }
        if content.is_empty() && urls.is_empty() {
            return Ok(Received::Ignored);
        }
        remember(&mut self.seen, key, 1000);
        self.services.retain(|(saved, _)| saved != chat);
        remember(&mut self.services, (chat.into(), service), 1000);
        let source = json!({"platform":"teams","chat_id":chat,"chat_name":conv["name"],"chat_type":chat_type,
            "user_id":actor,"user_name":sender["name"],"guild_id":tenant,"message_id":id});
        let message_type = ["text", "audio", "video", "photo", "document"][priority];
        Ok(Received::Message(
            json!({"text":content,"source":source,"message_type":message_type,
            "message_id":id,"media_urls":urls,"media_types":types}),
        ))
    }
}

pub struct Webhook<'a> {
    pub method: &'a str,
    pub path: &'a str,
    pub authorization: &'a str,
    pub body: &'a [u8],
    pub elapsed: Duration,
}

pub struct Media<'a> {
    pub mime: &'a str,
    pub name: &'a str,
    pub source: Source<'a>,
}

pub enum Source<'a> {
    Https(&'a str),
    Bytes(&'a [u8]),
}

pub fn standalone_send(
    config: Config,
    io: &mut dyn Transport,
    chat: &str,
    content: &str,
) -> Result<Value, Error> {
    if !valid_id(chat) {
        return Err(Error::InvalidRequest);
    }
    TeamsAdapter::new(config).send(io, chat, content, None)
}

pub fn get_chat_info(chat: &str) -> Value {
    json!({"name":chat,"type":"unknown","chat_id":chat})
}

fn file_type(extension: &str) -> &'static str {
    match extension.to_ascii_lowercase().as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        "wav" => "audio/wav",
        "mp3" => "audio/mpeg",
        "ogg" => "audio/ogg",
        "pdf" => "application/pdf",
        "txt" => "text/plain",
        "csv" => "text/csv",
        _ => "application/octet-stream",
    }
}

fn strip_mentions(mut input: &str) -> String {
    let mut result = String::new();
    while let Some((before, rest)) = input.split_once("<at>") {
        result.push_str(before);
        if let Some((name, after)) = rest.split_once("</at>") {
            if !name.contains('<') {
                input = after.trim_start();
                continue;
            }
        }
        result.push_str("<at>");
        input = rest;
    }
    result.push_str(input);
    result.trim().to_owned()
}

fn base64(input: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for part in input.chunks(3) {
        let bits = (usize::from(part[0]) << 16)
            | (usize::from(*part.get(1).unwrap_or(&0)) << 8)
            | usize::from(*part.get(2).unwrap_or(&0));
        for i in 0..4 {
            out.push(if i > part.len() {
                '='
            } else {
                ALPHABET[(bits >> (18 - i * 6)) & 63] as char
            });
        }
    }
    out
}

pub fn lookup_approval_label_keys(key: &str) -> Option<&'static str> {
    match key {
        "once" => Some("platform.teams.approval.resolved_once"),
        "session" => Some("platform.teams.approval.resolved_session"),
        "always" => Some("platform.teams.approval.resolved_always"),
        "deny" => Some("platform.teams.approval.resolved_deny"),
        _ => None,
    }
}

pub fn lookup_chat_types(key: &str) -> Option<&'static str> {
    match key {
        "personal" => Some("dm"),
        "groupChat" => Some("group"),
        "channel" => Some("channel"),
        _ => None,
    }
}

crate::native::patterns::compiled!(TEAMS_CONV_ID_PATTERN, r#"^[A-Za-z0-9:@\-_.]+$"#);

crate::native::patterns::compiled!(
    ENTRA_TENANT_PATTERN,
    r#"\A(?:[0-9a-fA-F]{8}(?:-[0-9a-fA-F]{4}){3}-[0-9a-fA-F]{12})\z"#
);

crate::native::inputs::fields! {
    Extra {
        client_id,
        host,
        port,
        service_url,
        tenant_id,
    }
    Payload {
        expires_in => 3600,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        cmd => "",
        desc => "",
        prompt_id => "",
        request_id,
    }
    Result {
        body,
        status => 200,
    }
}

pub const DEFAULT_PORT: usize = 3978;
pub const WEBHOOK_MAX_PENDING: usize = 4;
pub const WEBHOOK_BODY_TIMEOUT: f64 = 10.0;
pub const JWKS_MISS_WINDOW: f64 = 10.0;

crate::native::inputs::fields! {
    @module runtime_inputs;
    SendPayload {
        id,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Content {
        downloadurl_or_download_url ["downloadUrl", "download_url"],
        filetype_or_file_type ["fileType", "file_type"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Claims {
        aud,
        iss,
        tid,
    }
    Data {
        session_key => "",
    }
}

crate::native::inputs::assign! {
    Bindings {
        set_teams_sdk_available ["TEAMS_SDK_AVAILABLE"] => true,
    }
    BtnDataBase {
        set_request_id ["request_id"],
    }
}
