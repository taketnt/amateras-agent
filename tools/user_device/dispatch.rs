//! Enforce the live device, authenticated viewer, scoped tool policy and local consent.
use super::{
    descriptor::device_tool_names,
    routes::{DeviceRequestError as Error, DeviceResult, DeviceRoute, Routes, SessionDeviceRoute},
};
use crate::{
    approval::context::{ApprovalContext, ScopedGate},
    gateway::session_server_requests::Viewer,
};
use serde_json::{json, Value};

pub struct Request<'a> {
    pub task: &'a str,
    pub tool: &'a str,
    pub args: &'a Value,
    pub route: &'a SessionDeviceRoute,
    pub principal: &'a str,
    pub call_id: &'a str,
}
/// The host must bind approval to the exact request and check its live ownership atomically
/// when consuming the one-time permit. A lost reply is never retried here.
pub trait DeviceHost {
    type Permit;
    fn authorized_owner(&self, request: &Request<'_>) -> bool;
    fn cancelled(&self) -> bool;
    fn confirm(&mut self, request: &Request<'_>) -> DeviceResult<Self::Permit>;
    fn execute_once(&mut self, request: &Request<'_>, permit: Self::Permit) -> DeviceResult<Value>;
}
pub struct Dispatch<'a> {
    pub routes: &'a Routes,
    pub binding: &'a DeviceRoute,
    pub viewer: &'a Viewer<'a>,
    pub local: bool,
    pub context: &'a ApprovalContext,
    pub gate: &'a mut ScopedGate,
    pub descriptor: &'a Value,
}
impl Dispatch<'_> {
    pub fn connected(&self) -> bool {
        self.binding.connected(self.routes, self.viewer, self.local)
            && self.descriptor["device_id"] == self.binding.device_id()
            && self.context.session_id == self.binding.route.scope.session
            && self.context.requester_id == self.binding.owner
            && !self.context.tool_call_id.trim().is_empty()
            && !self.context.no_user_can_answer()
    }
    pub fn device_dispatch(
        &mut self,
        host: &mut impl DeviceHost,
        tool: &str,
        args: &Value,
    ) -> DeviceResult<Value> {
        if !device_tool_names(self.descriptor).contains(&tool) || args["device"] != "user" {
            return Err(Error::Invalid);
        }
        if tool == "terminal" && self.descriptor["shell_available"] != true {
            return Err(Error::Disconnected);
        }
        self.authorize_and_dispatch(host, tool, args)
    }
    pub(super) fn authorize_and_dispatch(
        &mut self,
        host: &mut impl DeviceHost,
        tool: &str,
        args: &Value,
    ) -> DeviceResult<Value> {
        if !self.connected() {
            return Err(Error::Disconnected);
        }
        let request = Request {
            task: self.binding.task_id(),
            tool,
            args,
            route: &self.binding.route,
            principal: &self.context.requester_id,
            call_id: &self.context.tool_call_id,
        };
        if host.cancelled() {
            return Err(Error::Cancelled);
        }
        if !host.authorized_owner(&request) {
            return Err(Error::Unauthorized);
        }
        self.gate
            .authorize(self.context, tool, args)
            .map_err(|_| Error::Unauthorized)?;
        if host.cancelled() {
            return Err(Error::Cancelled);
        }
        if !self.connected() || !host.authorized_owner(&request) {
            return Err(Error::Unauthorized);
        }
        let permit = host.confirm(&request)?;
        if host.cancelled() {
            return Err(Error::Cancelled);
        }
        if !self.connected() || !host.authorized_owner(&request) {
            return Err(Error::Unauthorized);
        }
        host.execute_once(&request, permit)
    }
}
pub fn clip(text: &str, limit: usize) -> String {
    let count = text.chars().count();
    if count <= limit {
        return text.into();
    }
    let kept = limit.saturating_sub(80);
    let note = format!("\n… ({} more characters not shown)", count - kept);
    text.chars()
        .take(kept)
        .chain(note.chars())
        .take(limit)
        .collect()
}
/// Render only to the trusted local approver, after applying its redaction policy.
pub fn describe(tool: &str, args: &Value, redact: impl Fn(&str) -> String) -> Value {
    let text = |key: &str| args[key].as_str().unwrap_or_default();
    let path = text("path");
    let (summary, detail) = match tool {
        "terminal" => {
            let command = text("command");
            let dir = text("workdir");
            let where_ = if dir.is_empty() {
                String::new()
            } else {
                format!(" in {dir}")
            };
            let action = if args["background"] == true {
                "Start a background command"
            } else {
                "Run a command"
            };
            (
                format!(
                    "{action}{where_}: {}",
                    command.trim().lines().next().unwrap_or_default()
                ),
                command.into(),
            )
        }
        "read_file" => (format!("Read {path}"), path.into()),
        "write_file" => (format!("Write {path}"), text("content").into()),
        "patch" if !text("patch").is_empty() => ("Apply a patch".into(), text("patch").into()),
        "patch" => (
            format!("Edit {path}"),
            format!(
                "--- replace ---\n{}\n--- with ---\n{}",
                text("old_string"),
                text("new_string")
            ),
        ),
        "search_files" => (
            format!(
                "Search {} for {}",
                if path.is_empty() { "." } else { path },
                text("pattern")
            ),
            args.to_string(),
        ),
        "computer_use" => (
            format!("Use your screen: {}", text("action")),
            args.to_string(),
        ),
        _ => (format!("Use {tool}"), args.to_string()),
    };
    json!({"summary":clip(&redact(&summary),500),"detail":clip(&redact(&detail),1_000_000)})
}

crate::native::inputs::fields! {
    Args {
        background,
        command || "",
        new_string || "",
        old_string || "",
        patch || "",
        path || "",
        workdir,
    }
    Kwargs {
        task_id,
    }
}
