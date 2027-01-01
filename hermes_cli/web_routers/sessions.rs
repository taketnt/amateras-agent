use crate::hermes_cli::web_server::{Kind, Param, Route};
pub const LIST_ROUTER: &[Route] = &[Route::new("GET", "/api/sessions", "get_sessions")
    .router("sessions")
    .params(&[
        Param::new("limit", Kind::Int, false)
            .fallback("20")
            .range(0, 100),
        Param::new("offset", Kind::Int, false)
            .fallback("0")
            .range(0, i64::MAX),
        Param::new("min_messages", Kind::Int, false).fallback("0"),
        Param::new("archived", Kind::Str, false).fallback("exclude"),
        Param::new("order", Kind::Str, false).fallback("created"),
        Param::new("source", Kind::Str, false),
        Param::new("sources", Kind::Str, false),
        Param::new("exclude_sources", Kind::Str, false),
        Param::new("cwd_prefix", Kind::Str, false),
        Param::new("full", Kind::Bool, false).fallback("false"),
        Param::new("profile", Kind::Str, false),
    ])];
pub const SEARCH_ROUTER: &[Route] = &[Route::new("GET", "/api/sessions/search", "search_sessions")
    .router("sessions")
    .params(&[
        Param::new("q", Kind::Str, false).fallback(""),
        Param::new("limit", Kind::Int, false).fallback("20"),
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
    .router("sessions")
    .body("BulkDeleteSessions", true),
    Route::new("POST", "/api/sessions/import", "import_sessions_endpoint").router("sessions"),
    Route::new(
        "GET",
        "/api/sessions/empty/count",
        "count_empty_sessions_endpoint",
    )
    .router("sessions")
    .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new(
        "DELETE",
        "/api/sessions/empty",
        "delete_empty_sessions_endpoint",
    )
    .router("sessions")
    .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("GET", "/api/sessions/stats", "get_session_stats")
        .router("sessions")
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("GET", "/api/sessions/{session_id}", "get_session_detail")
        .router("sessions")
        .params(&[
            Param::new("session_id", Kind::Str, true),
            Param::new("profile", Kind::Str, false),
        ]),
    Route::new(
        "GET",
        "/api/sessions/{session_id}/mutation-snapshot",
        "get_session_mutation_snapshot",
    )
    .router("sessions")
    .params(&[
        Param::new("session_id", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
    ]),
    Route::new(
        "GET",
        "/api/sessions/{session_id}/latest-descendant",
        "get_session_latest_descendant",
    )
    .router("sessions")
    .params(&[
        Param::new("session_id", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
    ]),
    Route::new(
        "GET",
        "/api/sessions/{session_id}/messages",
        "get_session_messages",
    )
    .router("sessions")
    .params(&[
        Param::new("session_id", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
        Param::new("limit", Kind::Int, false).range(0, i64::MAX),
        Param::new("offset", Kind::Int, false)
            .fallback("0")
            .range(0, i64::MAX),
        Param::new("order", Kind::Str, false),
        Param::new("include_compacted", Kind::Bool, false).fallback("false"),
        Param::new("inline_images", Kind::Bool, false).fallback("true"),
        Param::new("tool_preview_chars", Kind::Int, false).range(1, 65536),
        Param::new("before_cursor", Kind::Str, false),
    ]),
    Route::new(
        "GET",
        "/api/sessions/{session_id}/timeline",
        "get_session_timeline",
    )
    .router("sessions")
    .params(&[
        Param::new("session_id", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
        Param::new("limit", Kind::Int, false)
            .fallback("500")
            .range(1, 500),
        Param::new("after_row_id", Kind::Int, false)
            .fallback("0")
            .range(0, i64::MAX),
    ]),
    Route::new(
        "GET",
        "/api/sessions/{session_id}/messages/around",
        "get_session_messages_around",
    )
    .router("sessions")
    .params(&[
        Param::new("session_id", Kind::Str, true),
        Param::new("row_id", Kind::Int, true).range(1, i64::MAX),
        Param::new("profile", Kind::Str, false),
        Param::new("limit", Kind::Int, false)
            .fallback("120")
            .range(1, 120),
        Param::new("tool_preview_chars", Kind::Int, false).range(1, 65536),
    ]),
    Route::new(
        "GET",
        "/api/sessions/{session_id}/messages/{message_id}",
        "get_session_message",
    )
    .router("sessions")
    .params(&[
        Param::new("session_id", Kind::Str, true),
        Param::new("message_id", Kind::Int, true),
        Param::new("profile", Kind::Str, false),
        Param::new("inline_images", Kind::Bool, false).fallback("true"),
    ]),
    Route::new(
        "DELETE",
        "/api/sessions/{session_id}",
        "delete_session_endpoint",
    )
    .router("sessions")
    .params(&[
        Param::new("session_id", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
        Param::new("request_id", Kind::Str, false),
        Param::new("expected_revision", Kind::Int, false),
        Param::new("expected_generation", Kind::Int, false),
        Param::new("keep_pinned", Kind::Bool, false).fallback("false"),
    ]),
    Route::new(
        "POST",
        "/api/sessions/owner-backfill",
        "backfill_session_owner_profiles",
    )
    .router("sessions")
    .body("SessionOwnerBackfill", true),
    Route::new(
        "PATCH",
        "/api/sessions/{session_id}",
        "rename_session_endpoint",
    )
    .router("sessions")
    .body("SessionRename", true)
    .params(&[Param::new("session_id", Kind::Str, true)]),
    Route::new(
        "GET",
        "/api/sessions/{session_id}/export",
        "export_session_endpoint",
    )
    .router("sessions")
    .params(&[
        Param::new("session_id", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
    ]),
    Route::new("POST", "/api/sessions/prune", "prune_sessions_endpoint")
        .router("sessions")
        .body("SessionPrune", true),
];

pub const ORDERED_PRUNE_ROW_KEYS: &[&str] = &[
    "id",
    "source",
    "title",
    "model",
    "started_at",
    "last_active",
    "message_count",
];

pub const ORDERED_PRUNE_STR_FILTERS: &[&str] = &[
    "source",
    "title_like",
    "end_reason",
    "cwd_prefix",
    "model_like",
    "provider",
    "user_id",
    "chat_id",
    "chat_type",
    "branch_like",
];

pub const ORDERED_PRUNE_NUM_FILTERS: &[&str] = &[
    "min_messages",
    "max_messages",
    "min_tokens",
    "max_tokens",
    "min_cost",
    "max_cost",
    "min_tool_calls",
    "max_tool_calls",
];

crate::native::inputs::fields! {
    Message {
        content,
        display_kind,
        role,
        tool_calls,
    }
}

pub const SESSION_IMPORT_MAX_BYTES: usize = 25 * 1024 * 1024;

crate::native::inputs::fields! {
    @module runtime_inputs;
    DisplayView {
        content,
    }
}

crate::native::inputs::required! {
    Deleted {
        deleted,
    }
    Info {
        repo_root,
    }
    Message {
        content,
    }
    ProjectedCompaction {
        content,
    }
    Result {
        deleted,
        messages,
    }
    Row {
        last_active,
    }
    Session {
        ended_at,
        profile,
        turn_started_at,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Encoded {
        sa ["_sa"],
    }
    Row {
        last_active ["last_active"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Call {
        function,
        id || "",
    }
    Fn {
        arguments,
        name || "",
    }
    Info {
        repo_root,
    }
    Projected {
        display_kind,
    }
    Result {
        deleted_ids,
    }
    Row {
        ended_at,
        started_at,
    }
    Session {
        cwd || "",
    }
}

crate::native::inputs::edits! {
    Projected {
        pop_display_kind remove ["display_kind"] => null,
    }
}

crate::native::inputs::assign! {
    Out {
        set_by_source ["by_source"],
    }
    Pagination {
        set_has_more ["has_more"],
        set_next_cursor ["next_cursor"],
    }
    Payload {
        set_id ["id"],
        set_is_default_profile ["is_default_profile"],
        set_lineage_root ["lineage_root"],
        set_profile ["profile"],
        set_project_membership ["project_membership"],
        set_session_id ["session_id"],
    }
    Projected {
        set_display_content ["display_content"],
        set_display_kind ["display_kind"] => "hidden",
    }
    Result {
        set_messages ["messages"],
    }
    Session {
        set_continuation_kind ["continuation_kind"] => "compression",
        set_git_repo_root ["git_repo_root"],
        set_is_active ["is_active"],
        set_is_default_profile ["is_default_profile"],
        set_profile ["profile"],
        set_scheduler_owned ["scheduler_owned"],
        set_show_subagents ["show_subagents"],
        set_turn_started_at ["turn_started_at"] => null,
    }
}

crate::native::inputs::checks! {
    Message {
        content_is_not_null ["content"] ne => null,
        has_display_kind ["display_kind"] truthy,
        role_is_not_user ["role"] ne => "user",
        role_is_user ["role"] eq => "user",
    }
    Projected {
        has_display_kind ["display_kind"] truthy,
    }
    Session {
        source_is_cron ["source"] eq => "cron",
    }
}

crate::native::inputs::normalized! {
    Session {
        cwd_strip ["cwd"] trim false true => "",
        source_strip_lower ["source"] trim_lower true true => "",
    }
}
