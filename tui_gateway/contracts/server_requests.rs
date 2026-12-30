#[derive(serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ApprovalChoice {
    Once,
    Session,
    Always,
    Deny,
}
#[derive(serde::Serialize)]
pub struct ApprovalResult {
    pub choice: ApprovalChoice,
}

// Wire definitions for the supported gateway operations.
pub mod wire {
    use crate::contracts::base::{optional, required, wire_type, Shape::*};
    use crate::contracts::common::wire as common;
    wire_type!(ApprovalAccessLevel, Strings(&["read", "read_write"]));
    wire_type!(
        ApprovalChoice,
        Strings(&["once", "session", "always", "deny"])
    );
    wire_type!(
        ApprovalEffect,
        Object(
            &[
                required("action", &Named(&ApprovalEffectAction::MODEL)),
                optional("recipients", &List(&Text, usize::MAX)),
                optional("account", &Union(&[Text, Null])),
                optional("reversible", &Union(&[Boolean, Null])),
                optional("unreadable", &List(&Text, usize::MAX))
            ],
            false
        )
    );
    wire_type!(ApprovalEffectAction, Strings(&["send", "draft", "delete"]));
    wire_type!(
        ApprovalKind,
        Strings(&["command", "access", "network", "schedule", "schedule_edit"])
    );
    fn required_target(v: &serde_json::Value) -> Option<&'static str> {
        let key = match v["kind"].as_str() {
            Some("access") => "path",
            Some("network") => "host",
            _ => return None,
        };
        v[key]
            .as_str()
            .is_none_or(|s| s.trim().is_empty())
            .then_some(key)
    }
    wire_type!(
        ApprovalRequestParams,
        Object(
            &[
                required("session_id", &Text),
                required("request_id", &Text),
                optional("command", &Text),
                optional("description", &Text),
                optional("choices", &List(&Named(&ApprovalChoice::MODEL), usize::MAX)),
                optional("allow_permanent", &Union(&[Boolean, Null])),
                optional("allow_session", &Union(&[Boolean, Null])),
                optional("smart_denied", &Union(&[Boolean, Null])),
                optional("tool_name", &Union(&[Text, Null])),
                optional("gateway_session_id", &Union(&[Text, Null])),
                optional("kind", &Union(&[Named(&ApprovalKind::MODEL), Null])),
                optional("path", &Union(&[Text, Null])),
                optional(
                    "access",
                    &Union(&[Named(&ApprovalAccessLevel::MODEL), Null])
                ),
                optional("host", &Union(&[Text, Null])),
                optional("label", &Union(&[Text, Null])),
                optional("risk", &Union(&[Text, Null])),
                optional(
                    "jobs",
                    &Union(&[List(&Named(&common::ApprovalJob::MODEL), usize::MAX), Null])
                ),
                optional("runs_on", &Union(&[Text, Null])),
                optional(
                    "boundary",
                    &Union(&[Named(&common::ApprovalBoundary::MODEL), Null])
                ),
                optional("why", &Union(&[Text, Null])),
                optional(
                    "rule_proposal",
                    &Union(&[Named(&common::RuleProposal::MODEL), Null])
                ),
                optional("effect", &Union(&[Named(&ApprovalEffect::MODEL), Null])),
                optional(
                    "file_diff",
                    &Union(&[Named(&common::ApprovalFileDiff::MODEL), Null])
                )
            ],
            true
        ),
        Some(required_target)
    );
    wire_type!(
        ApprovalResult,
        Object(
            &[
                required("choice", &Named(&ApprovalChoice::MODEL)),
                optional("all", &Union(&[Boolean, Null])),
                optional("reason", &Union(&[Text, Null])),
                optional("include", &Union(&[List(&Integer, usize::MAX), Null]))
            ],
            false
        )
    );
    wire_type!(
        ClarifyQuestion,
        Object(
            &[
                required("qid", &Text),
                required("question", &Text),
                optional("choices", &Union(&[List(&Text, usize::MAX), Null])),
                optional("multi_select", &Boolean)
            ],
            false
        )
    );
    wire_type!(
        ClarifyRequestParams,
        Object(
            &[
                required("session_id", &Text),
                required(
                    "questions",
                    &List(&Named(&ClarifyQuestion::MODEL), usize::MAX)
                ),
                optional(
                    "answers",
                    &Union(&[Map(&Union(&[Text, Null]), usize::MAX), Null])
                ),
                optional("owner", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        ClarifyResult,
        Object(
            &[
                optional(
                    "answers",
                    &Union(&[Map(&Union(&[Text, Null]), usize::MAX), Null])
                ),
                optional(
                    "outcome",
                    &Union(&[Strings(&["submitted", "timed_out", "cancelled"]), Null])
                )
            ],
            false
        )
    );
    wire_type!(
        PluginRequestParams,
        Object(
            &[
                required("session_id", &Text),
                required("plugin", &Text),
                required("name", &Text),
                optional("payload", &Any)
            ],
            false
        )
    );
    wire_type!(
        PluginRequestResult,
        Object(
            &[
                required("ok", &Boolean),
                optional("value", &Any),
                optional("error", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        RequestCancelPayload,
        Object(
            &[
                required("id", &Text),
                required("method", &Text),
                required("reason", &Text)
            ],
            false
        )
    );
    wire_type!(
        SecretRequestParams,
        Object(
            &[
                required("session_id", &Text),
                required("env_var", &Text),
                required("prompt", &Text),
                optional("metadata", &Union(&[Map(&Any, usize::MAX), Null]))
            ],
            false
        )
    );
    wire_type!(
        SudoRequestParams,
        Object(
            &[required("session_id", &Text), optional("command", &Text)],
            false
        )
    );
    wire_type!(ValueResult, Object(&[required("value", &Text)], false));
}
