use crate::hermes_cli::web_server::{Kind, Param, Route};
pub const LIST_ROUTER: &[Route] = &[Route::new("GET", "/api/sessions", "get_sessions").params(&[
    Param::new("limit", Kind::Int, false).range(0, 100),
    Param::new("offset", Kind::Int, false).range(0, i64::MAX),
    Param::new("min_messages", Kind::Int, false),
    Param::new("archived", Kind::Str, false),
    Param::new("order", Kind::Str, false),
    Param::new("source", Kind::Str, false),
    Param::new("sources", Kind::Str, false),
    Param::new("exclude_sources", Kind::Str, false),
    Param::new("cwd_prefix", Kind::Str, false),
    Param::new("full", Kind::Bool, false),
    Param::new("profile", Kind::Str, false),
])];
pub const SEARCH_ROUTER: &[Route] = &[Route::new("GET", "/api/sessions/search", "search_sessions")
    .params(&[
        Param::new("q", Kind::Str, false),
        Param::new("limit", Kind::Int, false),
        Param::new("profile", Kind::Str, false),
        Param::new("source", Kind::Str, false),
        Param::new("sources", Kind::Str, false),
        Param::new("exclude_sources", Kind::Str, false),
    ])];
pub const MANAGE_ROUTER: &[Route] = &[
    Route::new(
        "POST",
        "/api/sessions/bulk-delete",
        "bulk_delete_sessions_endpoint",
    )
    .body("BulkDeleteSessions", true),
    Route::new("POST", "/api/sessions/import", "import_sessions_endpoint"),
    Route::new(
        "GET",
        "/api/sessions/empty/count",
        "count_empty_sessions_endpoint",
    )
    .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new(
        "DELETE",
        "/api/sessions/empty",
        "delete_empty_sessions_endpoint",
    )
    .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("GET", "/api/sessions/stats", "get_session_stats").params(&[Param::new(
        "profile",
        Kind::Str,
        false,
    )]),
    Route::new("GET", "/api/sessions/{session_id}", "get_session_detail").params(&[
        Param::new("session_id", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
    ]),
    Route::new(
        "GET",
        "/api/sessions/{session_id}/mutation-snapshot",
        "get_session_mutation_snapshot",
    )
    .params(&[
        Param::new("session_id", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
    ]),
    Route::new(
        "GET",
        "/api/sessions/{session_id}/latest-descendant",
        "get_session_latest_descendant",
    )
    .params(&[
        Param::new("session_id", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
    ]),
    Route::new(
        "GET",
        "/api/sessions/{session_id}/messages",
        "get_session_messages",
    )
    .params(&[
        Param::new("session_id", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
        Param::new("limit", Kind::Int, false).range(0, i64::MAX),
        Param::new("offset", Kind::Int, false).range(0, i64::MAX),
        Param::new("order", Kind::Str, false),
        Param::new("include_compacted", Kind::Bool, false),
        Param::new("inline_images", Kind::Bool, false),
        Param::new("tool_preview_chars", Kind::Int, false).range(1, 65536),
        Param::new("before_cursor", Kind::Str, false),
    ]),
    Route::new(
        "GET",
        "/api/sessions/{session_id}/timeline",
        "get_session_timeline",
    )
    .params(&[
        Param::new("session_id", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
        Param::new("limit", Kind::Int, false).range(1, 500),
        Param::new("after_row_id", Kind::Int, false).range(0, i64::MAX),
    ]),
    Route::new(
        "GET",
        "/api/sessions/{session_id}/messages/around",
        "get_session_messages_around",
    )
    .params(&[
        Param::new("session_id", Kind::Str, true),
        Param::new("row_id", Kind::Int, true).range(1, i64::MAX),
        Param::new("profile", Kind::Str, false),
        Param::new("limit", Kind::Int, false).range(1, 120),
        Param::new("tool_preview_chars", Kind::Int, false).range(1, 65536),
    ]),
    Route::new(
        "GET",
        "/api/sessions/{session_id}/messages/{message_id}",
        "get_session_message",
    )
    .params(&[
        Param::new("session_id", Kind::Str, true),
        Param::new("message_id", Kind::Int, true),
        Param::new("profile", Kind::Str, false),
        Param::new("inline_images", Kind::Bool, false),
    ]),
    Route::new(
        "DELETE",
        "/api/sessions/{session_id}",
        "delete_session_endpoint",
    )
    .params(&[
        Param::new("session_id", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
        Param::new("request_id", Kind::Str, false),
        Param::new("expected_revision", Kind::Int, false),
        Param::new("expected_generation", Kind::Int, false),
        Param::new("keep_pinned", Kind::Bool, false),
    ]),
    Route::new(
        "POST",
        "/api/sessions/owner-backfill",
        "backfill_session_owner_profiles",
    )
    .body("SessionOwnerBackfill", true),
    Route::new(
        "PATCH",
        "/api/sessions/{session_id}",
        "rename_session_endpoint",
    )
    .body("SessionRename", true)
    .params(&[Param::new("session_id", Kind::Str, true)]),
    Route::new(
        "GET",
        "/api/sessions/{session_id}/export",
        "export_session_endpoint",
    )
    .params(&[
        Param::new("session_id", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
    ]),
    Route::new("POST", "/api/sessions/prune", "prune_sessions_endpoint").body("SessionPrune", true),
];
