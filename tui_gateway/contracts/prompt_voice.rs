#[derive(serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PromptSubmitStatus {
    Streaming,
    Queued,
    Steered,
    Redirected,
    Cancelled,
}

// Wire definitions for the supported gateway operations.
pub mod wire {
    use crate::contracts::base::{optional, required, wire_type, Shape::*};
    use crate::contracts::common::wire as common;
    wire_type!(
        ApprovalPendingParams,
        Object(
            &[
                required("session_id", &Text),
                optional("profile", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        ApprovalPendingResult,
        Object(
            &[required(
                "approvals",
                &List(&Named(&common::PendingApproval::MODEL), usize::MAX)
            )],
            false
        )
    );
    wire_type!(
        ApprovalReceivedParams,
        Object(
            &[
                required("session_id", &Text),
                optional("profile", &Union(&[Text, Null])),
                required("request_id", &Text)
            ],
            false
        )
    );
    wire_type!(
        ApprovalReceivedResult,
        Object(&[required("acknowledged", &Boolean)], false)
    );
    wire_type!(
        ApprovalRespondParams,
        Object(
            &[
                required("session_id", &Text),
                optional("profile", &Union(&[Text, Null])),
                optional("choice", &Union(&[Text, Null])),
                optional("all", &Union(&[Boolean, Null])),
                optional("request_id", &Union(&[Text, Null])),
                optional("reason", &Union(&[Text, Null])),
                optional("include", &Union(&[List(&Integer, usize::MAX), Null]))
            ],
            false
        )
    );
    wire_type!(
        ApprovalRespondResult,
        Object(&[required("resolved", &Integer)], false)
    );
    wire_type!(
        ApprovalSaveRuleParams,
        Object(
            &[
                required("session_id", &Text),
                optional("profile", &Union(&[Text, Null])),
                required("request_id", &Text)
            ],
            false
        )
    );
    wire_type!(
        ApprovalSaveRuleResult,
        Object(
            &[
                required("status", &Named(&ApprovalSaveRuleStatus::MODEL)),
                optional("pattern_keys", &Union(&[List(&Text, usize::MAX), Null]))
            ],
            false
        )
    );
    wire_type!(
        ApprovalSaveRuleStatus,
        Strings(&[
            "saved",
            "already_covered",
            "already_saved",
            "pending",
            "unknown",
            "not_allowed",
            "profile_gone",
            "not_saved"
        ])
    );
    wire_type!(
        AttachedImageResult,
        Object(
            &[
                optional("name", &Union(&[Text, Null])),
                optional("width", &Union(&[Integer, Null])),
                optional("height", &Union(&[Integer, Null])),
                optional("token_estimate", &Union(&[Integer, Null])),
                required("attached", &Boolean),
                optional("path", &Union(&[Text, Null])),
                optional("count", &Union(&[Integer, Null])),
                optional("remainder", &Union(&[Text, Null])),
                optional("text", &Union(&[Text, Null])),
                optional("bytes", &Union(&[Integer, Null])),
                optional("message", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        AttachedMediaResult,
        Object(
            &[
                required("attached", &Boolean),
                optional("kind", &Union(&[Strings(&["audio", "video"]), Null])),
                optional("path", &Union(&[Text, Null])),
                optional("mime", &Union(&[Text, Null])),
                optional("name", &Union(&[Text, Null])),
                optional("count", &Union(&[Integer, Null])),
                optional("bytes", &Union(&[Integer, Null])),
                optional("remainder", &Union(&[Text, Null])),
                optional("text", &Union(&[Text, Null])),
                optional("message", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        ClarifyLockParams,
        Object(
            &[
                required("request_id", &Text),
                required("question_id", &Text),
                optional("answer", &Any),
                optional("profile", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        ClarifyLockResult,
        Object(
            &[
                required("status", &Named(&ClarifyLockStatus::MODEL)),
                optional("remaining", &Union(&[List(&Text, usize::MAX), Null]))
            ],
            false
        )
    );
    wire_type!(ClarifyLockStatus, Strings(&["ok", "expired"]));
    wire_type!(
        FileAttachParams,
        Object(
            &[
                required("session_id", &Text),
                optional("profile", &Union(&[Text, Null])),
                optional("path", &Union(&[Text, Null])),
                optional("data_url", &Union(&[Text, Null])),
                optional("name", &Union(&[Text, Null])),
                optional(
                    "staged_upload",
                    &Union(&[Named(&StagedFileUpload::MODEL), Null])
                )
            ],
            false
        )
    );
    wire_type!(
        FileAttachResult,
        Object(
            &[
                required("attached", &Boolean),
                required("name", &Text),
                required("path", &Text),
                required("ref_path", &Text),
                required("ref_text", &Text),
                required("uploaded", &Boolean)
            ],
            false
        )
    );
    wire_type!(
        ImageAttachBytesParams,
        Object(
            &[
                required("session_id", &Text),
                optional("profile", &Union(&[Text, Null])),
                optional("content_base64", &Union(&[Text, Null])),
                optional("data", &Union(&[Text, Null])),
                optional("filename", &Union(&[Text, Null])),
                optional("ext", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        ImageAttachParams,
        Object(
            &[
                required("session_id", &Text),
                optional("profile", &Union(&[Text, Null])),
                required("path", &Text)
            ],
            false
        )
    );
    wire_type!(
        ImageDetachParams,
        Object(
            &[
                required("session_id", &Text),
                optional("profile", &Union(&[Text, Null])),
                required("path", &Text)
            ],
            false
        )
    );
    wire_type!(
        ImageDetachResult,
        Object(
            &[required("detached", &Boolean), required("count", &Integer)],
            false
        )
    );
    wire_type!(
        MediaAttachBytesParams,
        Object(
            &[
                required("session_id", &Text),
                optional("profile", &Union(&[Text, Null])),
                optional("content_base64", &Union(&[Text, Null])),
                optional("data", &Union(&[Text, Null])),
                optional("filename", &Union(&[Text, Null])),
                optional("ext", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        MediaAttachParams,
        Object(
            &[
                required("session_id", &Text),
                optional("profile", &Union(&[Text, Null])),
                required("path", &Text)
            ],
            false
        )
    );
    wire_type!(
        PdfAttachParams,
        Object(
            &[
                required("session_id", &Text),
                optional("profile", &Union(&[Text, Null])),
                optional("path", &Union(&[Text, Null])),
                optional("content_base64", &Union(&[Text, Null])),
                optional("data", &Union(&[Text, Null])),
                optional("filename", &Union(&[Text, Null])),
                optional("first_page", &Union(&[Integer, Null])),
                optional("last_page", &Union(&[Integer, Null]))
            ],
            false
        )
    );
    wire_type!(
        PdfAttachResult,
        Object(
            &[
                required("attached", &Boolean),
                required("filename", &Text),
                required("pages_attached", &Integer),
                required("pages", &List(&Named(&PdfPage::MODEL), usize::MAX)),
                required("count", &Integer),
                required("text", &Text)
            ],
            false
        )
    );
    wire_type!(
        PdfPage,
        Object(
            &[
                optional("name", &Union(&[Text, Null])),
                optional("width", &Union(&[Integer, Null])),
                optional("height", &Union(&[Integer, Null])),
                optional("token_estimate", &Union(&[Integer, Null])),
                required("path", &Text),
                required("page", &Integer)
            ],
            false
        )
    );
    wire_type!(
        PromptSubmitParams,
        Object(
            &[
                required("session_id", &Text),
                optional("profile", &Union(&[Text, Null])),
                optional("text", &Any),
                optional("goal_resume", &Union(&[Text, Null])),
                optional("display_kind", &Union(&[Text, Null])),
                optional("interrupted", &Union(&[Boolean, Null])),
                optional("queued", &Union(&[Boolean, Null])),
                optional("surface", &Union(&[Text, Null])),
                optional("title_preview", &Union(&[Text, Null])),
                optional("reply_to", &Union(&[Map(&Any, usize::MAX), Null])),
                optional("truncate_before_user_ordinal", &Union(&[Integer, Null])),
                optional("truncate_before_row_id", &Union(&[Integer, Null])),
                optional("truncate_before_message_id", &Union(&[Text, Null])),
                optional("confirm_truncate", &Union(&[Boolean, Null])),
                optional("confirm_empty_truncate", &Union(&[Boolean, Null])),
                optional("confirm_deep_truncate", &Union(&[Boolean, Null])),
                optional(
                    "rebind_survivor_row_ids",
                    &Union(&[List(&Integer, usize::MAX), Null])
                )
            ],
            false
        )
    );
    wire_type!(
        PromptSubmitResult,
        Object(
            &[
                optional("status", &Union(&[Named(&PromptSubmitStatus::MODEL), Null])),
                optional("voice_stopped", &Union(&[Boolean, Null])),
                optional("user_row_id", &Union(&[Integer, Null])),
                optional(
                    "survivor_user_row_ids",
                    &Union(&[List(&Union(&[Integer, Null]), usize::MAX), Null])
                ),
                optional(
                    "survivor_row_id_map",
                    &Union(&[Map(&Union(&[Integer, Null]), usize::MAX), Null])
                ),
                optional("turn_isolation", &Union(&[Boolean, Null])),
                optional("admission_id", &Union(&[Text, Null])),
                optional("forwarded", &Union(&[Boolean, Null]))
            ],
            false
        )
    );
    wire_type!(
        PromptSubmitStatus,
        Strings(&["streaming", "queued", "steered", "redirected", "cancelled"])
    );
    wire_type!(
        RequestAnswerParams,
        Object(
            &[
                required("id", &Text),
                required("result", &Map(&Any, usize::MAX)),
                optional("profile", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        RequestAnswerResult,
        Object(
            &[required("status", &Named(&ClarifyLockStatus::MODEL))],
            false
        )
    );
    wire_type!(
        SideAgentParams,
        Object(
            &[
                required("session_id", &Text),
                optional("profile", &Union(&[Text, Null])),
                required("text", &Text),
                optional(
                    "attachments",
                    &Union(&[List(&Named(&SideAttachment::MODEL), usize::MAX), Null])
                )
            ],
            false
        )
    );
    wire_type!(
        SideAttachment,
        Object(&[required("path", &Text), required("mime", &Text)], false)
    );
    wire_type!(
        StagedFileUpload,
        Object(
            &[
                required("install_id", &Text),
                required("path", &Text),
                required("profile_home", &Text)
            ],
            false
        )
    );
    wire_type!(TaskIdResult, Object(&[required("task_id", &Text)], false));
}
