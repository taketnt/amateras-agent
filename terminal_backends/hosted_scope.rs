//! Hosted handles are checked against the caller's task scope on every operation.
use super::{config::lexical_path, terminal_scope::TerminalScope};
use serde_json::{json, Value};
use std::io::{self, ErrorKind, Read, Write};

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SandboxIdentity {
    tenant: String,
    agent: String,
}
fn quoted(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"._~-".contains(&b) {
            out.push(b as char)
        } else {
            out.push_str(&format!("%{b:02X}"))
        }
    }
    out
}
impl SandboxIdentity {
    pub fn new(tenant: &str, agent: &str) -> io::Result<Self> {
        if [tenant, agent]
            .iter()
            .any(|s| s.trim().is_empty() || s.chars().any(char::is_control))
        {
            return Err(denied());
        }
        Ok(Self {
            tenant: tenant.into(),
            agent: agent.into(),
        })
    }
    pub fn tenant(&self) -> &str {
        &self.tenant
    }
    pub fn agent(&self) -> &str {
        &self.agent
    }
    pub fn key(&self) -> String {
        format!("sandbox:{}/{}", quoted(&self.tenant), quoted(&self.agent))
    }
}
fn denied() -> io::Error {
    io::Error::new(
        ErrorKind::PermissionDenied,
        "Hosted sandbox identity mismatch",
    )
}
pub fn current_sandbox_key(scope: &TerminalScope) -> String {
    scope.owner().map(SandboxIdentity::key).unwrap_or_default()
}
pub fn sandbox_visible(scope: &TerminalScope, key: &str) -> bool {
    key == current_sandbox_key(scope)
}
pub fn sandbox_lexical_path(scope: &TerminalScope, path: &str) -> Option<String> {
    scope.owner().map(|_| lexical_path(path))
}
pub fn producer_fields(key: &str) -> Value {
    if key.is_empty() {
        json!({})
    } else {
        json!({"sandbox_key":key})
    }
}
pub fn event_visible(scope: &TerminalScope, event: &Value) -> bool {
    match event.get("sandbox_key") {
        None => event.is_object() && scope.owner().is_none(),
        Some(Value::String(key)) => sandbox_visible(scope, key),
        _ => false,
    }
}
pub fn require_identity(scope: &TerminalScope, identity: &SandboxIdentity) -> io::Result<()> {
    if scope.owner() == Some(identity) {
        Ok(())
    } else {
        Err(denied())
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessRef {
    pub sandbox: String,
    pub name: String,
}
pub trait RemoteProcess: Read + Write {
    fn poll(&mut self) -> io::Result<Option<i32>>;
    fn close(&mut self) -> io::Result<()>;
}
pub struct ProcessStream<P> {
    reference: ProcessRef,
    inner: P,
}
impl<P: RemoteProcess> ProcessStream<P> {
    pub fn reference(&self) -> &ProcessRef {
        &self.reference
    }
    fn check(&self, scope: &TerminalScope) -> io::Result<()> {
        if scope.owner().is_some() && sandbox_visible(scope, &self.reference.sandbox) {
            Ok(())
        } else {
            Err(denied())
        }
    }
    pub fn read(&mut self, scope: &TerminalScope, dest: &mut [u8]) -> io::Result<usize> {
        self.check(scope)?;
        self.inner.read(dest)
    }
    pub fn write(&mut self, scope: &TerminalScope, src: &[u8]) -> io::Result<usize> {
        self.check(scope)?;
        self.inner.write(src)
    }
    pub fn flush(&mut self, scope: &TerminalScope) -> io::Result<()> {
        self.check(scope)?;
        self.inner.flush()
    }
    pub fn close(&mut self, scope: &TerminalScope) -> io::Result<()> {
        self.check(scope)?;
        self.inner.close()
    }
    pub fn poll(&mut self, scope: &TerminalScope) -> io::Result<Option<i32>> {
        self.check(scope)?;
        self.inner.poll()
    }
}
pub trait HostedBackend {
    type Process: RemoteProcess;
    fn execute(&mut self, scope: &TerminalScope, request: &Value) -> io::Result<Value>;
    fn cleanup(&mut self, scope: &TerminalScope) -> io::Result<()>;
    fn stop_idle(&mut self, scope: &TerminalScope) -> io::Result<()>;
    fn start_process(
        &mut self,
        scope: &TerminalScope,
        name: &str,
        argv: &[String],
    ) -> io::Result<Self::Process>;
    fn attach_process(
        &mut self,
        scope: &TerminalScope,
        name: &str,
    ) -> io::Result<Option<Self::Process>>;
    fn stop_process(&mut self, scope: &TerminalScope, name: &str) -> io::Result<bool>;
}
pub trait HostedProvider {
    type Backend: HostedBackend;
    fn serves_hosted_scopes(&self) -> bool {
        false
    }
    fn create_environment(&self, scope: &TerminalScope, task_id: &str)
        -> io::Result<Self::Backend>;
}
pub struct ScopedEnvironment<B> {
    inner: B,
    identity: SandboxIdentity,
    owner: TerminalScope,
}
pub fn create_hosted_environment<P: HostedProvider>(
    scope: &TerminalScope,
    provider: &P,
) -> io::Result<ScopedEnvironment<P::Backend>> {
    let identity = scope.owner().ok_or_else(denied)?.clone();
    if !provider.serves_hosted_scopes() {
        return Err(denied());
    }
    let owner = scope.bind_terminal_task(Some(&identity.key()));
    let inner = provider.create_environment(&owner, &identity.key())?;
    Ok(ScopedEnvironment {
        inner,
        identity,
        owner,
    })
}
impl<B: HostedBackend> ScopedEnvironment<B> {
    pub fn admit_env(&self, scope: &TerminalScope) -> io::Result<()> {
        require_identity(scope, &self.identity)
    }
    pub fn execute(&mut self, scope: &TerminalScope, request: &Value) -> io::Result<Value> {
        self.admit_env(scope)?;
        self.inner.execute(scope, request)
    }
    pub fn start_process(
        &mut self,
        scope: &TerminalScope,
        name: &str,
        argv: &[String],
    ) -> io::Result<ProcessStream<B::Process>> {
        self.admit_env(scope)?;
        let inner = self.inner.start_process(scope, name, argv)?;
        Ok(ProcessStream {
            reference: ProcessRef {
                sandbox: self.identity.key(),
                name: name.into(),
            },
            inner,
        })
    }
    fn own(&self, scope: &TerminalScope, r: &ProcessRef) -> io::Result<()> {
        self.admit_env(scope)?;
        if self.identity.key() != r.sandbox {
            return Err(denied());
        }
        Ok(())
    }
    pub fn attach_process(
        &mut self,
        scope: &TerminalScope,
        r: &ProcessRef,
    ) -> io::Result<Option<ProcessStream<B::Process>>> {
        self.own(scope, r)?;
        Ok(self
            .inner
            .attach_process(scope, &r.name)?
            .map(|inner| ProcessStream {
                reference: r.clone(),
                inner,
            }))
    }
    pub fn stop_process(&mut self, scope: &TerminalScope, r: &ProcessRef) -> io::Result<bool> {
        self.own(scope, r)?;
        self.inner.stop_process(scope, &r.name)
    }
    pub fn cleanup(&mut self, caller: Option<&TerminalScope>) -> io::Result<()> {
        let scope = caller.unwrap_or(&self.owner);
        self.admit_env(scope)?;
        self.inner.cleanup(scope)
    }
    pub fn stop_idle(&mut self, caller: Option<&TerminalScope>) -> io::Result<()> {
        let scope = caller.unwrap_or(&self.owner);
        self.admit_env(scope)?;
        self.inner.stop_idle(scope)
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    ProcessRef {
        sandbox,
        name,
    }
}

crate::native::failure::named! {
    CrossAgentHandleRefused: ["PermissionError", "OSError", "Exception"],
    HostedSandboxRequired: ["RuntimeError", "Exception"],
}

pub const ORDERED_REQUIRED_OPERATIONS: &[&str] = &[
    "execute",
    "cleanup",
    "start_process",
    "attach_process",
    "stop_process",
    "stop_idle",
];

pub fn matches_lifecycle(value: &str) -> bool {
    matches!(value, "cleanup" | "stop_idle")
}
