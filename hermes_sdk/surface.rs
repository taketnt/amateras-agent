//! SDK approval and prompt declarations. Only the authority can apply a decision.
use super::services::Services;
pub use crate::approval::gate::Choice as ApprovalChoice;
use std::collections::BTreeMap;
#[derive(Clone, Debug)]
pub struct ApprovalDecision {
    pub request_id: String,
    pub request_digest: String,
    pub choice: ApprovalChoice,
}
#[derive(Clone, Debug)]
pub struct ApprovalRequest {
    pub schema_version: u32,
    pub request_id: String,
    pub digest: String,
    pub command: String,
    pub description: String,
    pub pattern_key: String,
    pub pattern_keys: Vec<String>,
    pub surface: String,
    pub timeout_seconds: f64,
    pub allowed_choices: Vec<ApprovalChoice>,
}
impl ApprovalRequest {
    pub fn respond(&self, choice: ApprovalChoice) -> ApprovalDecision {
        ApprovalDecision {
            request_id: self.request_id.clone(),
            request_digest: self.digest.clone(),
            choice: if self.allowed_choices.contains(&choice) {
                choice
            } else {
                ApprovalChoice::Deny
            },
        }
    }
    pub fn verify(&self, decision: &ApprovalDecision, elapsed: f64) -> ApprovalChoice {
        if self.request_id.is_empty()
            || self.request_id != decision.request_id
            || self.digest.is_empty()
            || self.digest != decision.request_digest
            || !self.allowed_choices.contains(&decision.choice)
            || !elapsed.is_finite()
            || elapsed < 0.0
            || !self.timeout_seconds.is_finite()
            || elapsed >= self.timeout_seconds
        {
            ApprovalChoice::Deny
        } else {
            decision.choice
        }
    }
}
#[derive(Clone, Debug, Default)]
pub struct PromptSession {
    pub session_id: String,
    pub conversation_id: String,
    pub model: String,
    pub provider: String,
    pub platform: String,
    pub profile_name: String,
    pub cwd: String,
    pub client: String,
    pub client_version: String,
}
pub type Presenter = Box<dyn Fn(&ApprovalRequest) -> ApprovalDecision + Send + Sync>;
pub struct ApprovalTransport {
    pub name: String,
    pub present: Presenter,
}
pub enum PromptContent {
    Text(String),
    Session(fn(&PromptSession) -> String),
    Scoped(fn(&PromptSession, &Services<'_>) -> String),
}
pub struct SystemPromptSection {
    pub id: String,
    pub content: PromptContent,
    pub max_chars: Option<usize>,
}
impl SystemPromptSection {
    pub fn render(&self, session: &PromptSession, services: &Services<'_>) -> String {
        let text = match &self.content {
            PromptContent::Text(s) => s.clone(),
            PromptContent::Session(f) => f(session),
            PromptContent::Scoped(f) => f(session, services),
        };
        text.chars()
            .take(self.max_chars.unwrap_or(usize::MAX))
            .collect()
    }
}
pub struct RedactionPatterns {
    pub patterns: Vec<String>,
}
pub type Resolver = Box<dyn Fn(&str) -> Option<BTreeMap<String, Option<String>>> + Send + Sync>;
pub struct SessionEnv {
    pub names: Vec<String>,
    pub resolver: Resolver,
}
impl SessionEnv {
    pub fn resolve(
        &self,
        sid: &str,
        allowed: impl Fn(&str) -> bool,
    ) -> BTreeMap<String, Option<String>> {
        let mut values = (self.resolver)(sid).unwrap_or_default();
        values.retain(|k, v| {
            self.names.contains(k)
                && allowed(k)
                && !k.is_empty()
                && k.bytes()
                    .all(|b| b.is_ascii_uppercase() || b == b'_' || b.is_ascii_digit())
                && ![
                    "TOKEN",
                    "PASSWORD",
                    "SECRET",
                    "API_KEY",
                    "CREDENTIAL",
                    "AUTHORIZATION",
                ]
                .iter()
                .any(|s| k.contains(*s))
                && !v.as_ref().is_some_and(|s| s.contains('\0'))
        });
        values
    }
}
pub enum Surface {
    Approval(ApprovalTransport),
    Section(SystemPromptSection),
    Redaction(RedactionPatterns),
    Env(SessionEnv),
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    PromptSession {
        session_id => "",
        conversation_id => "",
        model => "",
        provider => "",
        platform => "",
        profile_name => "",
        cwd => "",
        client => "",
        client_version => "",
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    RedactionPatterns {
        patterns,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn approvals_require_a_matching_live_request() {
        let request = ApprovalRequest {
            schema_version: 1,
            request_id: "r".into(),
            digest: "first".into(),
            command: "example".into(),
            description: String::new(),
            pattern_key: String::new(),
            pattern_keys: vec![],
            surface: "cli".into(),
            timeout_seconds: 5.,
            allowed_choices: vec![ApprovalChoice::Once],
        };
        let mut decision = request.respond(ApprovalChoice::Once);
        assert_eq!(request.verify(&decision, 4.), ApprovalChoice::Once);
        for elapsed in [5., -1., f64::NAN] {
            assert_eq!(request.verify(&decision, elapsed), ApprovalChoice::Deny);
        }
        decision.request_digest = "other".into();
        assert_eq!(request.verify(&decision, 0.), ApprovalChoice::Deny);
        assert_eq!(
            request.respond(ApprovalChoice::Always).choice,
            ApprovalChoice::Deny
        );
    }
}
