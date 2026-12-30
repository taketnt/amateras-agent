#[derive(serde::Serialize)]
pub struct Transcript<'a> {
    pub session_id: &'a str,
    pub limit: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cursor: Option<&'a str>,
}

// Wire definitions for the supported gateway operations.
pub mod wire {
    use crate::contracts::base::{optional, required, wire_type, Shape::*};
    use crate::contracts::common::wire as common;
    wire_type!(
        StoredTranscriptParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                required("session_id", &Text),
                optional("subagent_id", &Union(&[Text, Null])),
                optional("cursor", &Union(&[Text, Null])),
                optional("limit", &Integer),
                optional("order", &Strings(&["oldest", "latest"])),
                optional("inline_images", &Boolean)
            ],
            false
        )
    );
    wire_type!(
        StoredTranscriptResult,
        Object(
            &[
                required("session_id", &Text),
                required(
                    "rows",
                    &List(&Named(&StoredTranscriptRow::MODEL), usize::MAX)
                ),
                required("next_cursor", &Union(&[Text, Null])),
                required("reset", &Boolean),
                optional("subagent_id", &Union(&[Text, Null])),
                optional("available", &Union(&[Boolean, Null])),
                optional("running", &Union(&[Boolean, Null])),
                optional("child_session_id", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        StoredTranscriptRow,
        Object(
            &[
                required("role", &Text),
                optional("text", &Union(&[Text, Null])),
                optional("content", &Union(&[Any, Null])),
                optional("tool_call_id", &Union(&[Text, Null])),
                optional("timestamp", &Union(&[Number, Null])),
                optional("row_id", &Union(&[Integer, Null])),
                optional("display_kind", &Union(&[Text, Null])),
                optional("display_metadata", &Union(&[Any, Null])),
                optional("name", &Union(&[Text, Null])),
                optional("context", &Union(&[Text, Null])),
                optional("args", &Union(&[Map(&Any, usize::MAX), Null])),
                optional(
                    "labels",
                    &Union(&[List(&Named(&common::ToolLabel::MODEL), usize::MAX), Null])
                ),
                optional("reasoning", &Union(&[Text, Null])),
                required("row_kind", &Strings(&["message", "compaction"])),
                optional("compacted_messages", &Union(&[Integer, Null])),
                optional("truncated", &Union(&[Boolean, Null]))
            ],
            true
        )
    );
}
