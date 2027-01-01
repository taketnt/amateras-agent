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

crate::native::inputs::assign! {
    Payload {
        set_behind ["behind"],
        set_branch ["branch"],
        set_channel ["channel"],
        set_channel_selectable ["channel_selectable"],
        set_commits ["commits"],
        set_forced ["forced"] => true,
        set_message ["message"],
        set_update_available ["update_available"] => true,
    }
    Report {
        set_gateway_down ["gateway_down"],
        set_lines ["lines"],
        set_messaging_off ["messaging_off"],
        set_routines_paused ["routines_paused"],
        set_undo_archive ["undo_archive"],
    }
    Response {
        set_action_id ["action_id"],
        set_active_work ["active_work"],
        set_can_cancel ["can_cancel"],
        set_cancelled ["cancelled"],
        set_cancelling ["cancelling"],
        set_forced ["forced"],
        set_lines ["lines"],
        set_receipt ["receipt"],
        set_wait_remaining_s ["wait_remaining_s"],
        set_waiting_for_idle ["waiting_for_idle"],
    }
}

crate::native::inputs::checks! {
    Body {
        escalate_is_true ["escalate"] eq => true,
        force_is_true ["force"] eq => true,
    }
    Stamp {
        update_mechanism_is_external ["updateMechanism"] eq => "external",
    }
    Status {
        branch_is_not_null ["branch"] ne => null,
        channel_is_not_null ["channel"] ne => null,
        has_rollback ["rollback"] truthy,
    }
}

crate::native::inputs::normalized! {
    Body {
        action_strip_lower ["action"] trim_lower true false => "drain",
    }
}
