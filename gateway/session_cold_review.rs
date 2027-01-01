//! Read only the authorized active transcript. No implicit model or tool invocation.
use crate::persistence::{
    conversation::messages::{
        ConversationMessage, ConversationRequest, MessageRepository, TranscriptRead, TranscriptView,
    },
    core::identity::SessionId,
    sqlite::conversation::_store::transcript_paging::get_messages_page,
};
use rusqlite::Connection;
use serde_json::Value;
pub fn cold_review_history<R: MessageRepository>(
    repo: &R,
    target: &str,
) -> Result<Vec<Value>, R::Error> {
    let request = ConversationRequest {
        include_lineage: true,
        ..ConversationRequest::default()
    };
    let rows = repo.read_conversation(SessionId(target.to_owned()), request)?;
    Ok(rows
        .iter()
        .map(ConversationMessage::as_openai_message)
        .collect())
}
pub fn stored_transcript(db: &Connection, session: Option<&str>) -> rusqlite::Result<Vec<Value>> {
    let Some(sid) = session.filter(|s| !s.is_empty()) else {
        return Ok(vec![]);
    };
    let read = TranscriptRead {
        view: TranscriptView::Active,
        include_lineage: true,
        latest: false,
        limit: None,
        offset: 0,
        after_id: None,
        before_cursor: None,
        tool_preview_chars: None,
        extra_whole_tool_names: Default::default(),
    };
    let page = get_messages_page(db, sid, &read)?;
    if !page
        .rows
        .iter()
        .any(|r| matches!(r["role"].as_str(), Some("assistant" | "user")))
    {
        return Ok(vec![]);
    }
    page.rows
        .iter()
        .map(|r| {
            ConversationMessage::from_openai_message(r)
                .map(|m| m.as_openai_message())
                .map_err(|_| rusqlite::Error::InvalidQuery)
        })
        .collect()
}
pub struct ColdReview {
    pub session_key: String,
    pub session_id: String,
    pub history: Vec<Value>,
    pub focus: Option<String>,
    pub review_memory: bool,
    pub review_skills: bool,
}
/// The owner must authorize /refine for this exact route and session before constructing a review.
pub fn prepare_cold_refine(
    session_key: &str,
    session_id: &str,
    history: Vec<Value>,
    focus: &str,
    tools: &[String],
    authorize: impl FnOnce(&str, &str) -> bool,
) -> Result<ColdReview, &'static str> {
    if session_key.is_empty() || session_id.is_empty() || !authorize(session_key, session_id) {
        return Err("permission_denied");
    }
    if !history
        .iter()
        .any(|r| matches!(r["role"].as_str(), Some("user" | "assistant")))
    {
        return Err("empty_transcript");
    }
    Ok(ColdReview {
        session_key: session_key.into(),
        session_id: session_id.into(),
        history,
        focus: (!focus.is_empty()).then(|| focus.into()),
        review_memory: true,
        review_skills: tools.iter().any(|s| s == "skill_manage"),
    })
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Route {
        request_overrides,
    }
}

crate::native::inputs::required! {
    Route {
        model,
        runtime,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Pr {
        data_collection,
        ignore,
        only,
        order,
        require_parameters => false,
        sort,
    }
}
