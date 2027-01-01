use super::projection::{thaw, Event};
use serde_json::Value;
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Middleware {
    ToolRequest,
    ToolExecution,
    ModelRequest,
    ModelExecution,
}
impl Middleware {
    pub fn execution(self) -> bool {
        matches!(self, Self::ToolExecution | Self::ModelExecution)
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::ToolRequest => "tool_request",
            Self::ToolExecution => "tool_execution",
            Self::ModelRequest => "llm_request",
            Self::ModelExecution => "llm_execution",
        }
    }
}
pub struct MiddlewareContext<'a, S, T> {
    pub plugin_id: &'a str,
    pub session: &'a S,
    pub services: &'a T,
}
#[derive(Default)]
pub struct Trace {
    pub source: Option<String>,
    pub reason: Option<String>,
    pub name: Option<String>,
}
pub enum Effort {
    None,
    Minimal,
    Low,
    Medium,
    High,
    XHigh,
    Max,
}
pub enum EffortCarrier {
    ReasoningEffort,
    Reasoning,
    OutputConfig,
    ExtraBodyEffort,
    ExtraBodyReasoning,
}
pub struct EffortEdit {
    pub effort: Option<Effort>,
    pub carrier: Option<EffortCarrier>,
    pub enabled: Option<bool>,
}
pub struct ReplaceArgs {
    pub args: super::projection::Arguments,
    pub trace: Trace,
}
pub struct ReplaceRequest {
    pub request: super::projection::Arguments,
    pub reasoning: Option<EffortEdit>,
    pub trace: Trace,
}
pub struct BlockRequest {
    pub message: String,
}
pub struct Forward {
    pub value: Option<Value>,
    pub lossy: bool,
}
impl Forward {
    pub fn new(value: Option<&Value>, lossy: bool) -> Result<Self, &'static str> {
        Ok(Self {
            value: value.map(thaw).transpose()?,
            lossy,
        })
    }
}
#[derive(Debug)]
pub struct DownstreamFailed;
pub enum ToolResult {
    Forward(Forward),
    Return(Value),
}
pub type Next<'a> =
    Box<dyn FnOnce(Option<super::projection::Arguments>) -> Result<Forward, DownstreamFailed> + 'a>;
pub trait Handler<S, T> {
    fn tool_request(
        &self,
        _ctx: &MiddlewareContext<'_, S, T>,
        _event: &Event,
    ) -> Option<ReplaceArgs> {
        None
    }
    fn llm_request(
        &self,
        _ctx: &MiddlewareContext<'_, S, T>,
        _event: &Event,
    ) -> Result<Option<ReplaceRequest>, BlockRequest> {
        Ok(None)
    }
    fn tool_execution(
        &self,
        _ctx: &MiddlewareContext<'_, S, T>,
        _event: &Event,
        next: Next<'_>,
    ) -> Result<ToolResult, DownstreamFailed> {
        next(None).map(ToolResult::Forward)
    }
    fn llm_execution(
        &self,
        _ctx: &MiddlewareContext<'_, S, T>,
        _event: &Event,
        next: Next<'_>,
    ) -> Result<Forward, DownstreamFailed> {
        next(None)
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = true)
    Trace {
        source => null,
        reason => null,
        name => null,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    BlockRequest {
        message,
    }
}
