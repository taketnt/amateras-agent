use crate::hermes_cli::web_server::{Kind, Param, Route};
pub const ROUTER: &[Route] = &[
    Route::new("GET", "/api/ssh/ownership", "get_ssh_ownership"),
    Route::new("GET", "/api/health", "get_health"),
    Route::new("GET", "/api/host/identity", "get_host_identity"),
    Route::new("GET", "/api/health/idle", "get_health_idle"),
    Route::new("POST", "/api/health/retirement", "post_health_retirement"),
    Route::new("GET", "/api/status", "get_status").params(&[Param::new(
        "profile",
        Kind::Str,
        false,
    )]),
    Route::new("GET", "/api/system/stats", "get_system_stats"),
    Route::new("GET", "/api/curator", "get_curator_status").params(&[Param::new(
        "profile",
        Kind::Str,
        false,
    )]),
    Route::new("PUT", "/api/curator/paused", "set_curator_paused")
        .body("CuratorPause", true)
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("POST", "/api/curator/run", "run_curator").params(&[Param::new(
        "profile",
        Kind::Str,
        false,
    )]),
    Route::new("GET", "/api/learning/graph", "get_learning_graph").params(&[Param::new(
        "profile",
        Kind::Str,
        false,
    )]),
    Route::new("GET", "/api/learning/node", "get_learning_node").params(&[
        Param::new("id", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
    ]),
    Route::new("DELETE", "/api/learning/node", "delete_learning_node")
        .body("LearningNodeRef", true)
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("PUT", "/api/learning/node", "update_learning_node")
        .body("LearningNodeEdit", true)
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("POST", "/api/ops/prompt-size", "run_prompt_size").params(&[Param::new(
        "profile",
        Kind::Str,
        false,
    )]),
    Route::new("POST", "/api/ops/dump", "run_dump").params(&[Param::new(
        "profile",
        Kind::Str,
        false,
    )]),
    Route::new("POST", "/api/ops/config-migrate", "run_config_migrate").params(&[Param::new(
        "profile",
        Kind::Str,
        false,
    )]),
    Route::new("POST", "/api/ops/debug-share", "run_debug_share_endpoint")
        .body("DebugShareRequest", false)
        .params(&[Param::new("profile", Kind::Str, false)]),
];
pub const LOGS_ROUTER: &[Route] = &[Route::new("GET", "/api/logs", "get_logs").params(&[
    Param::new("file", Kind::Str, false),
    Param::new("lines", Kind::Int, false),
    Param::new("level", Kind::Str, false),
    Param::new("component", Kind::Str, false),
    Param::new("search", Kind::Str, false),
    Param::new("profile", Kind::Str, false),
])];
