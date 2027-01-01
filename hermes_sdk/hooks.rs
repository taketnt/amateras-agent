//! SDK subscriptions. Validate event snapshots and action types before returning proposals.
use super::projection::{self, Event, Field};
pub use super::{actions::*, ids::*, jobs::*};
use serde_json::{json, Value};
#[derive(Clone, Copy)]
pub struct Hook {
    pub name: &'static str,
    pub event: &'static str,
    pub phase: &'static str,
}
pub const HOOKS: &[Hook] = &[
    Hook {
        name: "pre_approval_request",
        event: "ApprovalRequested",
        phase: "observe",
    },
    Hook {
        name: "post_approval_response",
        event: "ApprovalReported",
        phase: "observe",
    },
    Hook {
        name: "pre_command",
        event: "CommandSeen",
        phase: "observe",
    },
    Hook {
        name: "post_curator_run",
        event: "CuratorFinished",
        phase: "observe",
    },
    Hook {
        name: "post_gateway_admission",
        event: "Admitted",
        phase: "observe",
    },
    Hook {
        name: "pre_gateway_dispatch",
        event: "Inbound",
        phase: "observe",
    },
    Hook {
        name: "gateway_platform_event",
        event: "PlatformEvent",
        phase: "observe",
    },
    Hook {
        name: "on_room_member_activity",
        event: "RoomActivity",
        phase: "observe",
    },
    Hook {
        name: "on_human_input_request",
        event: "HumanWaitStarted",
        phase: "observe",
    },
    Hook {
        name: "on_human_input_resolved",
        event: "HumanWaitEnded",
        phase: "observe",
    },
    Hook {
        name: "on_kanban_dispatch_tick",
        event: "DispatchTick",
        phase: "observe",
    },
    Hook {
        name: "kanban_task_blocked",
        event: "TaskBlocked",
        phase: "observe",
    },
    Hook {
        name: "kanban_task_claimed",
        event: "TaskClaimed",
        phase: "observe",
    },
    Hook {
        name: "kanban_task_completed",
        event: "TaskCompleted",
        phase: "observe",
    },
    Hook {
        name: "on_kanban_task_updated",
        event: "TaskUpdated",
        phase: "observe",
    },
    Hook {
        name: "on_kanban_worker_stale_claim",
        event: "StaleClaim",
        phase: "observe",
    },
    Hook {
        name: "on_kanban_worker_exited",
        event: "WorkerExited",
        phase: "observe",
    },
    Hook {
        name: "on_kanban_worker_spawned",
        event: "WorkerSpawned",
        phase: "observe",
    },
    Hook {
        name: "transform_api_error_classification",
        event: "ClassifyFailure",
        phase: "observe",
    },
    Hook {
        name: "transform_llm_output",
        event: "ModelOutput",
        phase: "transform",
    },
    Hook {
        name: "post_auxiliary_call",
        event: "AuxFinished",
        phase: "observe",
    },
    Hook {
        name: "pre_auxiliary_call",
        event: "AuxSending",
        phase: "observe",
    },
    Hook {
        name: "api_request_error",
        event: "ApiFailed",
        phase: "observe",
    },
    Hook {
        name: "post_api_request",
        event: "ApiReceived",
        phase: "observe",
    },
    Hook {
        name: "pre_api_request",
        event: "ApiSending",
        phase: "observe",
    },
    Hook {
        name: "pre_background_review",
        event: "BackgroundReview",
        phase: "observe",
    },
    Hook {
        name: "on_session_finalize",
        event: "SessionClosing",
        phase: "observe",
    },
    Hook {
        name: "post_compaction",
        event: "Compacted",
        phase: "observe",
    },
    Hook {
        name: "on_session_delete",
        event: "SessionsDeleted",
        phase: "observe",
    },
    Hook {
        name: "on_session_open",
        event: "SessionOpened",
        phase: "observe",
    },
    Hook {
        name: "on_session_reset",
        event: "SessionReset",
        phase: "observe",
    },
    Hook {
        name: "on_session_start",
        event: "SessionStarted",
        phase: "observe",
    },
    Hook {
        name: "on_session_prompt",
        event: "PromptOpened",
        phase: "observe",
    },
    Hook {
        name: "on_session_prompt_settled",
        event: "PromptSettled",
        phase: "observe",
    },
    Hook {
        name: "on_skill_lifecycle",
        event: "SkillChanged",
        phase: "observe",
    },
    Hook {
        name: "on_stream_delta",
        event: "StreamDelta",
        phase: "observe",
    },
    Hook {
        name: "on_stream_end",
        event: "StreamEnded",
        phase: "observe",
    },
    Hook {
        name: "on_stream_start",
        event: "StreamStarted",
        phase: "observe",
    },
    Hook {
        name: "subagent_start",
        event: "ChildRequested",
        phase: "observe",
    },
    Hook {
        name: "subagent_stop",
        event: "ChildFinished",
        phase: "observe",
    },
    Hook {
        name: "transform_terminal_output",
        event: "TerminalOutput",
        phase: "transform",
    },
    Hook {
        name: "pre_tool_call",
        event: "ToolProposed",
        phase: "observe",
    },
    Hook {
        name: "pre_tool_call",
        event: "ToolProposed",
        phase: "decide",
    },
    Hook {
        name: "pre_tool_call",
        event: "ToolProposed",
        phase: "edit",
    },
    Hook {
        name: "post_tool_call",
        event: "ToolFinished",
        phase: "observe",
    },
    Hook {
        name: "on_tool_start",
        event: "ToolStarted",
        phase: "observe",
    },
    Hook {
        name: "transform_tool_result",
        event: "ToolResultReady",
        phase: "transform",
    },
    Hook {
        name: "pre_transcription",
        event: "Transcribing",
        phase: "observe",
    },
    Hook {
        name: "pre_llm_call",
        event: "TurnInput",
        phase: "observe",
    },
    Hook {
        name: "pre_verify",
        event: "VerifyStop",
        phase: "observe",
    },
    Hook {
        name: "on_session_end",
        event: "TurnEnded",
        phase: "observe",
    },
    Hook {
        name: "on_interim_message",
        event: "InterimMessage",
        phase: "observe",
    },
    Hook {
        name: "agent_loop_stopped",
        event: "LoopStopped",
        phase: "observe",
    },
    Hook {
        name: "post_llm_call",
        event: "TurnReply",
        phase: "observe",
    },
    Hook {
        name: "on_steer_drained",
        event: "SteerDrained",
        phase: "observe",
    },
];
pub fn descriptor(name: &str, phase: &str) -> Option<&'static Hook> {
    HOOKS.iter().find(|h| h.name == name && h.phase == phase)
}
pub enum Snapshot {
    Projected(Event),
    Kanban(JobEvent),
    ModelOutput(Value),
}
impl Hook {
    pub fn snapshot(&self, payload: &Value, schema: &[Field]) -> Result<Snapshot, &'static str> {
        if !payload.is_object() {
            return Err("expected event object");
        }
        match self.event {
            "ModelOutput" => {
                let mut out = json!({"response_text":payload["response_text"].as_str().ok_or("missing response_text")?});
                for k in ["session_id", "model", "platform", "turn_id"] {
                    if !payload[k].is_null() {
                        out[k] = payload[k].as_str().ok_or("invalid event text")?.into();
                    } else if k != "turn_id" {
                        out[k] = "".into();
                    }
                }
                Ok(Snapshot::ModelOutput(out))
            }
            "DispatchTick" | "TaskBlocked" | "TaskClaimed" | "TaskCompleted" | "TaskUpdated"
            | "StaleClaim" | "WorkerExited" | "WorkerSpawned" => {
                JobEvent::from_snapshot(self.event, payload).map(Snapshot::Kanban)
            }
            "Inbound" | "Admitted" | "LoopStopped" | "ApprovalRequested" | "ApprovalReported"
            | "HumanWaitStarted" | "HumanWaitEnded" | "PromptOpened" | "PromptSettled"
            | "RoomActivity" | "Transcribing" | "PlatformEvent" | "CommandSeen" => {
                super::messaging::project(self.event, payload).map(Snapshot::Projected)
            }
            _ => {
                let present = payload.get("present").unwrap_or(payload);
                let exit = present.get("turn_exit_reason").is_some()
                    || present
                        .as_array()
                        .is_some_and(|a| a.iter().any(|s| s == "turn_exit_reason"));
                let event = if self.event == "TurnEnded"
                    && payload["interrupted"] == true
                    && payload["turn_id"].as_str().is_none_or(str::is_empty)
                    && !exit
                {
                    "InterruptedCleanup"
                } else {
                    self.event
                };
                projection::project(event, payload, schema).map(Snapshot::Projected)
            }
        }
    }
}
fn compact(mut v: Value) -> Value {
    if let Some(m) = v.as_object_mut() {
        m.retain(|_, v| !v.is_null());
    }
    v
}
/// The wire action "approve" means request approval. Final decisions always belong to the host gate.
pub fn lower(h: &Hook, result: Option<Action>) -> crate::gateway::hooks::HookResult {
    let Some(action) = result else {
        return Ok(None);
    };
    if descriptor(h.name, h.phase).is_none_or(|d| d.event != h.event) {
        return Err("invalid hook");
    }
    use Action::*;
    let v = match (h.name, h.phase, action) {
        ("pre_tool_call", "decide", Tool(ToolDecision::ToolBlock { message }))
            if !message.is_empty() =>
        {
            json!({"action":"block","message":message})
        }
        ("pre_tool_call", "decide", Tool(ToolDecision::RequestApproval { message, rule_key })) => {
            json!({"action":"approve","message":message,"rule_key":rule_key})
        }
        ("pre_tool_call", "edit", ModifyArgs { patch }) if !patch.is_empty() => {
            json!({"action":"modify","args":projection::thaw(&Value::Object(patch))?})
        }
        ("pre_llm_call", _, Turn(TurnAction::BlockTurn { message })) => {
            json!({"action":"block","message":message})
        }
        ("pre_llm_call", _, Turn(TurnAction::AddContext { text })) => json!({"context":text}),
        ("pre_verify", _, ContinueTurn { message }) => {
            json!({"action":"continue","message":message})
        }
        ("transform_terminal_output", _, ReplaceOutput(text))
        | ("transform_tool_result", _, ReplaceResult(text)) => Value::String(text),
        ("transform_llm_output", _, ModelOutput(text)) if !text.is_empty() => Value::String(text),
        ("pre_background_review", _, SkipSkills) => json!({"action":"skip_skills"}),
        ("pre_gateway_dispatch", _, Gateway(GatewayAction::Allow)) => json!({"action":"allow"}),
        ("pre_gateway_dispatch", _, Gateway(GatewayAction::RewriteText { text })) => {
            json!({"action":"rewrite","text":text})
        }
        ("pre_gateway_dispatch", _, Gateway(GatewayAction::Skip { reason })) => {
            json!({"action":"skip","reason":reason})
        }
        ("post_gateway_admission", _, Handled { reply }) => {
            json!({"action":"handled","reply":reply})
        }
        ("on_session_finalize", _, Notice(text)) => json!({"message":text}),
        (
            "pre_transcription",
            _,
            TranscriptionOverrides {
                model,
                language,
                prompt,
            },
        ) => json!({"model":model,"language":language,"prompt":prompt}),
        ("transform_api_error_classification", _, Classification(c)) => {
            let context = c
                .error_context
                .map(|m| projection::thaw(&Value::Object(m)))
                .transpose()?;
            json!({"reason":c.reason.as_str(),"retryable":c.retryable,"should_compress":c.should_compress,
                "should_rotate_credential":c.should_rotate_credential,"should_fallback":c.should_fallback,
                "message":c.message,"error_context":context})
        }
        _ => return Err("wrong or invalid hook action"),
    };
    Ok(Some(compact(v)))
}
pub fn handler(
    h: &'static Hook,
    schema: &'static [Field],
    run: impl Fn(Snapshot) -> Result<Option<Action>, &'static str> + Send + Sync + 'static,
) -> crate::gateway::hooks::Handler {
    crate::gateway::hooks::sync_handler(move |name, payload| {
        if name != h.name {
            return Err("wrong hook name");
        }
        lower(h, run(h.snapshot(payload, schema)?)?)
    })
}

crate::native::inputs::fields! {
    Payload {
        interrupted,
        turn_id,
    }
}

crate::native::inputs::required! {
    Args {
        patch,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Present {
        turn_exit_reason ["turn_exit_reason"],
    }
}

crate::native::inputs::checks! {
    Payload {
        interrupted_is_true ["interrupted"] eq => true,
    }
}
