//! An approved hook may advise or block. Modified tools always require their own ScopedGate check.
use super::{
    consent::Consent,
    registry::Registration,
    rewake::{wake_output, WAKE_EXIT_CODE},
    spawn::{split_command_line, Cancellation, HookHost, HookRequest, HookResult},
    spec::ShellHookSpec,
    wire::{
        is_json_object, parse_response, serialize_payload, Payload, DEFAULT_BLOCK_MESSAGE,
        MAX_OUTPUT,
    },
};
use crate::approval::context::{ApprovalContext, ScopedGate};
use serde_json::{json, Value};
use std::time::{Duration, Instant};
pub const BLOCK_EXIT_CODE: i32 = 2;
fn fail_closed(s: &ShellHookSpec, reason: &str) -> Option<Value> {
    (s.fail_closed && s.event == "pre_tool_call")
        .then(|| json!({"action":"block","message":format!("hook failed closed: {reason}")}))
}
pub fn evaluate_result(s: &ShellHookSpec, r: &HookResult) -> Option<Value> {
    if !r.bounded() {
        return fail_closed(s, "output exceeded limit");
    }
    let parsed = parse_response(&s.event, &r.stdout);
    if s.event == "pre_tool_call" && r.returncode == BLOCK_EXIT_CODE {
        if parsed.as_ref().is_some_and(|v| v["action"] == "block") {
            return parsed;
        }
        let stderr: String = r.stderr.trim().chars().take(100_000).collect();
        return Some(
            json!({"action":"block","message":if stderr.is_empty(){DEFAULT_BLOCK_MESSAGE}else{&stderr}}),
        );
    }
    if parsed.is_none() && r.returncode != 0 {
        return fail_closed(s, "nonzero exit without directive");
    }
    if parsed.is_none() && !r.stdout.trim().is_empty() && !is_json_object(&r.stdout) {
        return fail_closed(s, "invalid JSON response");
    }
    parsed
}
pub struct Invocation<'a> {
    pub registration: &'a Registration,
    pub consent: &'a Consent,
    pub ctx: &'a ApprovalContext,
    pub payload: Payload<'a>,
    pub script: &'a [u8],
    pub cancel: &'a Cancellation,
}
impl Invocation<'_> {
    /// Runs only on an explicit host call. A rejected or stale invocation must not be retried implicitly.
    pub fn run_once(
        &self,
        gate: &mut ScopedGate,
        host: &mut impl HookHost,
    ) -> Result<Option<Value>, &'static str> {
        let reg = self.registration;
        let s = reg.spec();
        let p = &self.payload;
        if !s.valid() || !host.features().allowed() || reg.cancelled() || self.cancel.cancelled() {
            return Err("inactive hook");
        }
        if self.ctx.session_id.is_empty()
            || p.session() != self.ctx.session_id
            || p.profile != reg.profile
            || self.consent.profile() != p.profile
        {
            return Err("wrong hook scope");
        }
        if !s.matches_tool(p.tool_name, |pattern, tool| host.fullmatch(pattern, tool)) {
            return Ok(None);
        }
        if self.consent.pinned(s) != Some(reg.digest.as_str()) {
            return Err("stale hook registration");
        }
        self.consent.verify(s, self.script)?;
        let argv = split_command_line(&s.command)?;
        let stdin = serialize_payload(&s.event, p)?;
        if !host.approve_public_input(&argv, p, &stdin) {
            return Err("hook input refused");
        }
        let args = json!({"command":s.command,"argv":argv,"profile":p.profile,"cwd":p.cwd,"hook_event_name":s.event,
            "tool_name":p.tool_name,"scope":reg.key(),"script_sha256":reg.digest});
        gate.authorize(self.ctx, "shell_hook", &args)?;
        let request = HookRequest {
            registration: reg,
            argv: &argv,
            script: self.script,
            stdin_json: &stdin,
            cwd: p.cwd,
            deadline: Instant::now() + Duration::from_secs(s.timeout),
            cancel: self.cancel,
            output_limit: MAX_OUTPUT,
        };
        if request.stopped() || !host.features().allowed() {
            return Err("hook cancelled");
        }
        let result = host.run_approved(&request);
        if self.cancel.cancelled() || reg.cancelled() || !host.features().allowed() {
            return Err("hook cancelled");
        }
        if request.stopped() {
            return Ok(fail_closed(s, "deadline exceeded"));
        }
        let Ok(output) = result else {
            return Ok(fail_closed(s, "host execution failed"));
        };
        if !output.bounded() || !host.approve_public_output(&output) {
            return Err("hook output refused");
        }
        if s.async_rewake {
            return Ok(Some(
                json!({"wake":(output.returncode==WAKE_EXIT_CODE).then(||wake_output(&output))}),
            ));
        }
        Ok(evaluate_result(s, &output))
    }
}
pub const STDERR_LOG_LIMIT: usize = 400;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Parsed {
        action,
    }
}

crate::native::inputs::required! {
    Result {
        returncode,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Kwargs {
        tool_name,
    }
}

crate::native::inputs::assign! {
    Result {
        set_parsed ["parsed"],
    }
}

crate::native::inputs::checks! {
    Parsed {
        action_is_block ["action"] eq => "block",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exit_two_blocks_modification() {
        let s = super::super::spec::iter_configured_hooks(
            &json!({"hooks":{"pre_tool_call":[{"command":"a","fail_closed":true}]}}),
        )
        .remove(0);
        let result = HookResult {
            returncode: 2,
            stdout: r#"{"action":"modify","args":{}}"#.into(),
            stderr: "stop".into(),
        };
        assert_eq!(evaluate_result(&s, &result).unwrap()["message"], "stop");
        assert_eq!(
            evaluate_result(
                &s,
                &HookResult {
                    returncode: 0,
                    stdout: "?".into(),
                    stderr: String::new()
                }
            )
            .unwrap()["action"],
            "block"
        );
    }
}
