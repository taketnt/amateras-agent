//! Human decision transport. The host supplies redacted display text and enforces policy.
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    fmt::Write,
    future::Future,
    io::{self, Read},
    sync::{
        atomic::{AtomicUsize, Ordering},
        mpsc, Arc,
    },
    task::{Context, Poll, Wake, Waker},
    thread,
    time::{Duration, Instant},
};

const MAX_ACTIVE_TRANSPORT_WORKERS: usize = 8;
static ACTIVE: AtomicUsize = AtomicUsize::new(0);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ApprovalDecision {
    pub request_id: String,
    pub request_digest: String,
    pub choice: String,
}

pub struct RequestFields {
    pub command: String,
    pub description: String,
    pub pattern_key: String,
    pub pattern_keys: Vec<String>,
    pub surface: String,
    pub allow_session: bool,
    pub allow_permanent: bool,
    pub timeout: Duration,
}

#[derive(Debug)]
pub struct ApprovalRequest {
    pub schema_version: u8,
    pub request_id: String,
    pub digest: String,
    pub command: String,
    pub description: String,
    pub pattern_key: String,
    pub pattern_keys: Vec<String>,
    pub surface: String,
    pub timeout: Duration,
    pub allowed_choices: Vec<&'static str>,
}

// Python's default ASCII escaping uses UTF-16 surrogate pairs for non-BMP code points.
fn canonical(value: &Value) -> String {
    let raw = value.to_string();
    let mut result = String::with_capacity(raw.len());
    for c in raw.encode_utf16() {
        if c >= 127 {
            let _ = write!(result, "\\u{c:04x}");
        } else {
            result.push(c as u8 as char);
        }
    }
    result
}

impl ApprovalRequest {
    pub fn create(fields: RequestFields, session_key: &str) -> io::Result<Self> {
        let mut bytes = [0u8; 16];
        std::fs::File::open("/dev/urandom")?.read_exact(&mut bytes)?;
        bytes[6] = (bytes[6] & 0x0f) | 0x40;
        bytes[8] = (bytes[8] & 0x3f) | 0x80;
        Ok(Self::bind(
            fields,
            session_key,
            format!("{:032x}", u128::from_be_bytes(bytes)),
        ))
    }
    fn bind(fields: RequestFields, session_key: &str, request_id: String) -> Self {
        let mut choices = vec!["once"];
        if fields.allow_session {
            choices.push("session");
        }
        if fields.allow_permanent {
            choices.push("always");
        }
        choices.push("deny");
        let timeout_seconds = if fields.timeout.subsec_nanos() == 0 {
            json!(fields.timeout.as_secs())
        } else {
            json!(fields.timeout.as_secs_f64())
        };
        let binding = json!({
            "allowed_choices":choices,"command":fields.command,"description":fields.description,
            "pattern_key":fields.pattern_key,"pattern_keys":fields.pattern_keys,"request_id":request_id,
            "schema_version":1,"session_key":session_key,"surface":fields.surface,
            "timeout_seconds":timeout_seconds
        });
        let digest = format!("{:x}", Sha256::digest(canonical(&binding).as_bytes()));
        Self {
            schema_version: 1,
            request_id,
            digest,
            command: fields.command,
            description: fields.description,
            pattern_key: fields.pattern_key,
            pattern_keys: fields.pattern_keys,
            surface: fields.surface,
            timeout: fields.timeout,
            allowed_choices: choices,
        }
    }
    pub fn respond(&self, choice: &str) -> ApprovalDecision {
        ApprovalDecision {
            request_id: self.request_id.clone(),
            request_digest: self.digest.clone(),
            choice: choice.into(),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct ApprovalTransportResult {
    pub choice: String,
    pub failure: Option<&'static str>,
}
fn deny(reason: &'static str) -> ApprovalTransportResult {
    ApprovalTransportResult {
        choice: "deny".into(),
        failure: Some(reason),
    }
}

pub type Present = Arc<dyn Fn(Arc<ApprovalRequest>) -> Option<ApprovalDecision> + Send + Sync>;
pub struct RegisteredApprovalTransport {
    pub name: String,
    pub present: Present,
    pub plugin_id: String,
    pub profile_home: std::path::PathBuf,
}

struct Slot;
impl Drop for Slot {
    fn drop(&mut self) {
        ACTIVE.fetch_sub(1, Ordering::AcqRel);
    }
}

struct Notify(thread::Thread);
impl Wake for Notify {
    fn wake(self: Arc<Self>) {
        self.0.unpark();
    }
}

/// Drive a self-contained future only on the transport worker.
pub fn async_present<F, T>(present: F) -> Present
where
    F: Fn(Arc<ApprovalRequest>) -> T + Send + Sync + 'static,
    T: Future<Output = Option<ApprovalDecision>> + 'static,
{
    Arc::new(move |request| {
        let waker = Waker::from(Arc::new(Notify(thread::current())));
        let mut cx = Context::from_waker(&waker);
        let mut future = Box::pin(present(request));
        loop {
            match future.as_mut().poll(&mut cx) {
                Poll::Ready(value) => return value,
                Poll::Pending => thread::park(),
            }
        }
    })
}

pub fn invoke_approval_transport(
    present: Present,
    request: ApprovalRequest,
    timeout: Duration,
    poll_interval: Duration,
    mut on_poll: impl FnMut(),
    mut interrupted: impl FnMut() -> bool,
) -> ApprovalTransportResult {
    if ACTIVE
        .fetch_update(Ordering::AcqRel, Ordering::Acquire, |n| {
            (n < MAX_ACTIVE_TRANSPORT_WORKERS).then_some(n + 1)
        })
        .is_err()
    {
        return deny("busy");
    }
    let slot = Slot;
    let Some(deadline) = Instant::now().checked_add(timeout) else {
        return deny("timeout");
    };
    let request = Arc::new(request);
    let worker_request = Arc::clone(&request);
    let (sender, rx) = mpsc::sync_channel(1);
    let worker = thread::Builder::new()
        .name(format!(
            "approval-transport-{}",
            request.request_id.chars().take(8).collect::<String>()
        ))
        .spawn(move || {
            let _slot = slot;
            let answer = present(worker_request);
            let _ = sender.send((answer, Instant::now()));
        });
    if worker.is_err() {
        return deny("error");
    }
    let interval = poll_interval.max(Duration::from_millis(1));
    loop {
        if interrupted() {
            return deny("interrupted");
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return deny("timeout");
        }
        match rx.recv_timeout(remaining.min(interval)) {
            Err(mpsc::RecvTimeoutError::Timeout) => on_poll(),
            Err(mpsc::RecvTimeoutError::Disconnected) => return deny("error"),
            Ok((_, at)) if at > deadline => return deny("timeout"),
            Ok((None, _)) => return deny("invalid"),
            Ok((Some(answer), _)) => {
                if answer.request_id != request.request_id
                    || answer.request_digest != request.digest
                {
                    return deny("stale");
                }
                if !request.allowed_choices.contains(&answer.choice.as_str()) {
                    return deny("invalid");
                }
                return ApprovalTransportResult {
                    choice: answer.choice,
                    failure: None,
                };
            }
        }
    }
}

/// Bind a trusted human transport to the existing per-session tool gate.
/// The renderer must supply redacted display fields and can refuse to display an operation.
pub fn tool_gate(
    policy: crate::approval::tool_policy::Policy,
    session: String,
    transport: Present,
    mut render: impl FnMut(&str, &Value) -> Option<RequestFields> + Send + 'static,
) -> crate::approval::gate::Gate {
    use crate::approval::{
        gate::{Choice, Gate},
        preapproved,
    };
    Gate::new(policy, move |name, args, durable| {
        if preapproved::refuse(&session, "tool", name).is_some() {
            return Choice::Deny;
        }
        let Some(mut fields) = render(name, args) else {
            return Choice::Deny;
        };
        fields.allow_permanent &= durable;
        let timeout = fields.timeout;
        let Ok(request) = ApprovalRequest::create(fields, &session) else {
            return Choice::Deny;
        };
        let result = invoke_approval_transport(
            transport.clone(),
            request,
            timeout,
            Duration::from_secs(1),
            || {},
            || false,
        );
        match result.choice.as_str() {
            "once" => Choice::Once,
            "session" => Choice::Session,
            "always" if durable => Choice::Always,
            _ => Choice::Deny,
        }
    })
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    ApprovalDecision {
        request_id,
        request_digest,
        choice,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn request() -> ApprovalRequest {
        ApprovalRequest::bind(
            RequestFields {
                command: "表示😀".into(),
                description: "説明".into(),
                pattern_key: "k".into(),
                pattern_keys: vec!["k".into()],
                surface: "cli".into(),
                allow_session: true,
                allow_permanent: false,
                timeout: Duration::from_secs(300),
            },
            "chat",
            "0".repeat(32),
        )
    }
    fn invoke(p: Present) -> ApprovalTransportResult {
        invoke_approval_transport(
            p,
            request(),
            Duration::from_secs(2),
            Duration::from_millis(10),
            || {},
            || false,
        )
    }
    #[test]
    fn session_scope_and_digest() {
        assert_eq!(
            request().digest,
            "f89daff4b270d9e68b90cbaa785706ecd72d46eddca9b6f496e81d4d7e612d38"
        );
        assert_eq!(
            invoke(async_present(|r| async move { Some(r.respond("session")) })).choice,
            "session"
        );
        assert_eq!(
            invoke(Arc::new(|r| Some(r.respond("always")))).failure,
            Some("invalid")
        );
        assert_eq!(
            invoke(Arc::new(|r| {
                let mut d = r.respond("once");
                d.request_digest.clear();
                Some(d)
            }))
            .failure,
            Some("stale")
        );
    }
    #[cfg(unix)]
    #[test]
    fn session_choice_is_bound_to_exact_tool_arguments() {
        use crate::approval::tool_policy::Policy;
        let calls = Arc::new(AtomicUsize::new(0));
        let count = calls.clone();
        let transport: Present = Arc::new(move |request| {
            count.fetch_add(1, Ordering::SeqCst);
            assert!(!request.allowed_choices.contains(&"always"));
            Some(request.respond("session"))
        });
        let mut gate = tool_gate(
            Policy::parse(&json!({"send":"ask"})).unwrap(),
            "test-session".into(),
            transport,
            |name, args| {
                Some(RequestFields {
                    command: name.into(),
                    description: args["room"].as_str()?.into(),
                    pattern_key: "send".into(),
                    pattern_keys: vec![],
                    surface: "cli".into(),
                    allow_session: true,
                    allow_permanent: true,
                    timeout: Duration::from_secs(2),
                })
            },
        );
        for room in ["first", "first", "second"] {
            gate.authorize("send", &json!({"room":room})).unwrap();
        }
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }
    #[test]
    fn interruption_and_timeout_fail_closed() {
        for interrupted in [false, true] {
            let result = invoke_approval_transport(
                Arc::new(|r| Some(r.respond("once"))),
                request(),
                Duration::ZERO,
                Duration::ZERO,
                || {},
                || interrupted,
            );
            assert_eq!(result.choice, "deny");
            assert_eq!(
                result.failure,
                Some(if interrupted {
                    "interrupted"
                } else {
                    "timeout"
                })
            );
        }
    }
}
