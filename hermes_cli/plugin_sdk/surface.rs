//! Display-only approval and prompt adapters for a generation-scoped plugin.
use super::services::Services;
use serde_json::{json, Value};
use std::{future::Future, pin::Pin, time::Instant};
type Result<T> = std::result::Result<T, &'static str>;
#[derive(Clone)]
pub struct ApprovalRequest {
    pub schema_version: u64,
    pub request_id: String,
    pub digest: String,
    pub command: String,
    pub description: String,
    pub pattern_key: String,
    pub pattern_keys: Vec<String>,
    pub surface: String,
    pub timeout_seconds: f64,
    pub allowed_choices: Vec<String>,
}
pub struct ApprovalDecision {
    pub request_id: String,
    pub request_digest: String,
    pub choice: String,
}
impl ApprovalRequest {
    pub fn respond(&self, choice: &str) -> Result<ApprovalDecision> {
        if !matches!(choice, "once" | "session" | "always" | "deny")
            || !self.allowed_choices.iter().any(|s| s == choice)
        {
            return Err("unavailable approval scope");
        }
        Ok(ApprovalDecision {
            request_id: self.request_id.clone(),
            request_digest: self.digest.clone(),
            choice: choice.into(),
        })
    }
    pub fn display(&self) -> Value {
        json!({"schema_version":self.schema_version,"request_id":self.request_id,"digest":self.digest,
            "command":self.command,"description":self.description,"pattern_key":self.pattern_key,
            "pattern_keys":self.pattern_keys,"surface":self.surface,"timeout_seconds":self.timeout_seconds,
            "allowed_choices":self.allowed_choices})
    }
    fn validate(&self) -> Result<()> {
        if self.request_id.trim().is_empty()
            || self.digest.trim().is_empty()
            || !self.timeout_seconds.is_finite()
            || self.timeout_seconds <= 0.0
        {
            return Err("invalid approval request");
        }
        Ok(())
    }
}
pub fn encode(answer: ApprovalDecision) -> Value {
    json!([answer.request_id, answer.request_digest, answer.choice])
}
pub fn decode(reply: &Value, request: &ApprovalRequest) -> Result<ApprovalDecision> {
    request.validate()?;
    let Some([Value::String(id), Value::String(hash), Value::String(choice)]) =
        reply.as_array().map(Vec::as_slice)
    else {
        return Err("malformed approval reply");
    };
    if id != &request.request_id || hash != &request.digest {
        return Err("approval request mismatch");
    }
    request.respond(choice)
}
pub async fn approval_presenter<F: Future<Output = Result<Value>>>(
    request: &ApprovalRequest,
    callback: impl FnOnce(Value) -> F,
) -> Result<ApprovalDecision> {
    request.validate()?;
    let start = Instant::now();
    let reply = callback(request.display()).await?;
    if start.elapsed().as_secs_f64() >= request.timeout_seconds {
        return Err("expired approval");
    }
    decode(&reply, request)
}
const FIELDS: [&str; 9] = [
    "session_id",
    "conversation_id",
    "model",
    "provider",
    "platform",
    "profile_name",
    "cwd",
    "client",
    "client_version",
];
pub fn prompt_projection(info: &Value) -> Value {
    Value::Object(
        FIELDS
            .into_iter()
            .filter_map(|k| {
                info.get(k)
                    .filter(|v| v.is_string())
                    .map(|v| (k.to_owned(), v.clone()))
            })
            .collect(),
    )
}
pub enum Content {
    Text(String),
    Render(fn(&Value) -> String),
    WithServices(fn(&Value, Services<'_>) -> String),
}
pub fn render(
    content: &Content,
    info: &Value,
    services: Services<'_>,
    max_chars: Option<usize>,
) -> Result<String> {
    services.ensure_active()?;
    let mut session = prompt_projection(info);
    for key in FIELDS {
        if session[key].is_null() {
            session[key] = json!("");
        }
    }
    let text = match content {
        Content::Text(s) => s.clone(),
        Content::Render(f) => f(&session),
        Content::WithServices(f) => f(&session, services),
    };
    services.ensure_active()?;
    Ok(text.chars().take(max_chars.unwrap_or(usize::MAX)).collect())
}
pub fn env_resolver(names: &[String], values: &Value, public: impl Fn(&str) -> bool) -> Value {
    Value::Object(
        names
            .iter()
            .filter(|k| public(k))
            .filter_map(|k| {
                let v = values.get(k)?;
                (v.is_string() || v.is_null()).then(|| (k.clone(), v.clone()))
            })
            .collect(),
    )
}
pub type Presenter = fn(ApprovalRequest) -> Pin<Box<dyn Future<Output = Result<ApprovalDecision>>>>;
pub enum Surface {
    ApprovalTransport {
        name: String,
        present: Presenter,
    },
    SystemPromptSection {
        id: String,
        content: Content,
        max_chars: Option<usize>,
    },
    RedactionPatterns(Vec<String>),
    SessionEnv {
        names: Vec<String>,
        resolver: fn(&str) -> Value,
    },
}
pub struct BoundSurface<'a> {
    surface: &'a Surface,
    services: Services<'a>,
}
impl BoundSurface<'_> {
    pub async fn approval_handler(&self, request: &ApprovalRequest) -> Result<Value> {
        let Surface::ApprovalTransport { present, .. } = self.surface else {
            return Err("not a presenter");
        };
        self.services.ensure_active()?;
        let result = approval_presenter(request, |_| async {
            Ok(encode(present(request.clone()).await?))
        })
        .await?;
        self.services.ensure_active()?;
        Ok(encode(result))
    }
    pub fn prompt(&self, info: &Value) -> Result<String> {
        let Surface::SystemPromptSection {
            content, max_chars, ..
        } = self.surface
        else {
            return Err("not a prompt");
        };
        render(content, info, self.services, *max_chars)
    }
    pub fn env(&self, session: &str, public: impl Fn(&str) -> bool) -> Result<Value> {
        let Surface::SessionEnv { names, resolver } = self.surface else {
            return Err("not session settings");
        };
        self.services.ensure_active()?;
        let values = env_resolver(names, &resolver(session), public);
        self.services.ensure_active()?;
        Ok(values)
    }
}
pub trait Registrar<'a> {
    fn register_approval_presenter(&mut self, name: &str, bound: BoundSurface<'a>) -> Result<()>;
    fn register_prompt_renderer(
        &mut self,
        id: &str,
        bound: BoundSurface<'a>,
        max_chars: Option<usize>,
    ) -> Result<()>;
    fn register_redaction_patterns(&mut self, patterns: &[String]) -> Result<()>;
    fn register_session_env(&mut self, names: &[String], bound: BoundSurface<'a>) -> Result<()>;
}
pub fn bind_surfaces<'a>(
    ctx: &mut dyn Registrar<'a>,
    surfaces: &'a [Surface],
    services: Services<'a>,
) -> Result<()> {
    for surface in surfaces {
        services.ensure_active()?;
        let bound = BoundSurface { surface, services };
        match surface {
            Surface::ApprovalTransport { name, .. } => {
                ctx.register_approval_presenter(name, bound)?
            }
            Surface::SystemPromptSection { id, max_chars, .. } => {
                ctx.register_prompt_renderer(id, bound, *max_chars)?
            }
            Surface::RedactionPatterns(patterns) => ctx.register_redaction_patterns(patterns)?,
            Surface::SessionEnv { names, .. } => ctx.register_session_env(names, bound)?,
        }
    }
    services.ensure_active()
}

crate::native::inputs::required! {
    Data {
        allowed_choices,
        pattern_keys,
    }
}

crate::native::inputs::assign! {
    Data {
        set_allowed_choices ["allowed_choices"],
        set_pattern_keys ["pattern_keys"],
    }
}
