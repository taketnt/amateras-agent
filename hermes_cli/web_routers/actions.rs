use crate::hermes_cli::web_server::{Kind, Param, Route};
pub const ROUTER: &[Route] = &[
    Route::new("POST", "/api/gateway/restart", "restart_gateway")
        .router("actions")
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("GET", "/api/gateway/migrate/plan", "gateway_migrate_plan").router("actions"),
    Route::new("POST", "/api/gateway/migrate", "gateway_migrate").router("actions"),
    Route::new("POST", "/api/gateway/drain", "gateway_drain").router("actions"),
];
pub const STATUS_ROUTER: &[Route] =
    &[
        Route::new("GET", "/api/actions/{name}/status", "get_action_status")
            .router("actions")
            .params(&[
                Param::new("name", Kind::Str, true),
                Param::new("lines", Kind::Int, false).fallback("200"),
                Param::new("action_id", Kind::Str, false),
                Param::new("profile", Kind::Str, false),
            ]),
    ];

pub fn lookup_update_refusal_error_codes(key: &str) -> Option<&'static str> {
    match key {
        "docker" | "image-marker" | "image-marker-invalid" => Some("docker_update_unsupported"),
        "apt" => Some("apt_update_required"),
        "nix" => Some("nix_update_unsupported"),
        _ => None,
    }
}

pub fn matches_allowed_update_channels(value: &str) -> bool {
    matches!(value, "stable" | "canary" | "main")
}

crate::native::inputs::fields! {
    Body {
        action => "drain",
        action_id,
        channel,
        escalate,
        force,
        suppress_notification => false,
    }
}

pub const ACTION_LOG_TAIL_MAX_BYTES: usize = 256 * 1024;
pub const ACTION_LOG_TAIL_INITIAL_CHUNK_BYTES: usize = 8 * 1024;
pub const ACTION_LOG_TAIL_MAX_CHUNK_BYTES: usize = 64 * 1024;

crate::native::inputs::fields! {
    @module runtime_inputs;
    ActionReceiptSummary {
        action_id,
        finished_at,
        outcome,
    }
    QueriedReceipt {
        action_id,
    }
    Receipt {
        fleet,
        followups,
        outcome,
        post_update || {},
        pre_update || {},
        user_action,
    }
    Stamp {
        update_mechanism ["updateMechanism"],
    }
}

crate::native::inputs::required! {
    Receipt {
        outcome,
    }
    Response {
        waiting_for_idle,
    }
    Result {
        was_draining,
    }
    Row {
        at,
        sha,
    }
    Status {
        held,
    }
    WaitState {
        can_cancel,
        cancelling,
        wait_remaining_s,
        waiting_for_idle,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Response {
        action_id ["action_id"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Result {
        exit_code,
        pid,
        running,
    }
    Status {
        ahead_of_release ["aheadOfRelease"],
        behind,
        branch,
        commits => [],
        held,
        rollback,
        source_version ["sourceVersion"],
    }
}
