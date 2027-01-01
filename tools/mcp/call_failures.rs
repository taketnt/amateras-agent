//! Transport adapters classify failures at the point where delivery is known.
//! Do not include authentication headers, response bodies or full URLs in errors.
use super::models::sanitize_error;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailureKind {
    NotDispatched,
    Timeout,
    Interrupted,
    Closed,
    Parse,
    Protocol,
    Cancelled,
    Transport,
    StdioExited,
}
#[derive(Clone)]
pub struct CallFailure {
    pub kind: FailureKind,
    pub status: Option<u16>,
    pub code: Option<i64>,
    pub(crate) message: String,
    pub causes: Vec<CallFailure>,
}
impl CallFailure {
    pub fn new(kind: FailureKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            status: None,
            code: None,
            message: message.into(),
            causes: vec![],
        }
    }
    pub fn with_status(mut self, status: u16) -> Self {
        self.status = Some(status);
        self
    }
    pub fn with_code(mut self, code: i64) -> Self {
        self.code = Some(code);
        self
    }
    pub fn with_causes(mut self, causes: Vec<CallFailure>) -> Self {
        self.causes = causes;
        self
    }
    pub fn only_cancellation(&self) -> bool {
        if self.causes.is_empty() {
            self.kind == FailureKind::Cancelled
        } else {
            self.causes.iter().all(Self::only_cancellation)
        }
    }
    pub fn root(&self) -> &Self {
        let mut current = self;
        while let Some(child) = current
            .causes
            .iter()
            .find(|v| !v.only_cancellation())
            .or_else(|| current.causes.first())
        {
            current = child
        }
        current
    }
    pub fn never_dispatched(&self) -> bool {
        self.kind == FailureKind::NotDispatched
            && self.status.is_none()
            && self.code.is_none()
            && self.causes.iter().all(Self::never_dispatched)
    }
}
pub fn mcp_call_failed_message(exc: &CallFailure) -> String {
    let root = exc.root();
    let status = root
        .status
        .or(exc.status)
        .map(|s| format!(" (HTTP {s})"))
        .unwrap_or_default();
    let code = root.code.map(|c| format!(" (RPC {c})")).unwrap_or_default();
    let msg = sanitize_error(&root.message);
    let msg = crate::approval::preapproved::safe_target(&msg);
    format!("MCP call failed ({:?}){code}{status}. {msg}", root.kind)
}
impl std::fmt::Display for CallFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&mcp_call_failed_message(self))
    }
}
impl std::fmt::Debug for CallFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Display::fmt(self, f)
    }
}
impl std::error::Error for CallFailure {}

crate::native::inputs::required! {
    Rejection {
        body,
        method,
        status,
        url,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Rejection {
        body,
    }
}

crate::native::inputs::checks! {
    Rejection {
        has_body ["body"] truthy,
    }
}
