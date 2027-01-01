use crate::hermes_cli::web_server::{Kind, Param, Route};
pub const ROUTER: &[Route] = &[
    Route::new("GET", "/api/cron/jobs", "list_cron_jobs")
        .router("cron")
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("GET", "/api/cron/jobs/{job_id}", "get_cron_job")
        .router("cron")
        .params(&[
            Param::new("job_id", Kind::Str, true),
            Param::new("profile", Kind::Str, false),
        ]),
    Route::new("GET", "/api/cron/jobs/{job_id}/runs", "list_cron_job_runs")
        .router("cron")
        .params(&[
            Param::new("job_id", Kind::Str, true),
            Param::new("profile", Kind::Str, false),
            Param::new("limit", Kind::Int, false).fallback("20"),
        ]),
    Route::new("POST", "/api/cron/jobs", "create_cron_job")
        .router("cron")
        .body("CronJobCreate", true)
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new(
        "GET",
        "/api/cron/jobs/paused/{draft_id}",
        "paused_cron_target",
    )
    .router("cron")
    .params(&[
        Param::new("draft_id", Kind::Uuid, true),
        Param::new("profile", Kind::Str, true),
    ]),
    Route::new(
        "POST",
        "/api/cron/jobs/paused/{draft_id}",
        "create_paused_cron_job",
    )
    .router("cron")
    .body("CronJobCreate", true)
    .params(&[
        Param::new("draft_id", Kind::Uuid, true),
        Param::new("profile", Kind::Str, true),
        Param::new("expected_profile", Kind::Str, false),
        Param::new("expected_install", Kind::Str, false),
    ]),
    Route::new(
        "GET",
        "/api/cron/delivery-targets",
        "get_cron_delivery_targets",
    )
    .router("cron")
    .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("PUT", "/api/cron/jobs/{job_id}", "update_cron_job")
        .router("cron")
        .body("CronJobUpdate", true)
        .params(&[
            Param::new("job_id", Kind::Str, true),
            Param::new("profile", Kind::Str, false),
        ]),
    Route::new("POST", "/api/cron/jobs/{job_id}/pause", "pause_cron_job")
        .router("cron")
        .params(&[
            Param::new("job_id", Kind::Str, true),
            Param::new("profile", Kind::Str, false),
        ]),
    Route::new("POST", "/api/cron/jobs/{job_id}/resume", "resume_cron_job")
        .router("cron")
        .params(&[
            Param::new("job_id", Kind::Str, true),
            Param::new("profile", Kind::Str, false),
        ]),
    Route::new(
        "POST",
        "/api/cron/jobs/{job_id}/trigger",
        "trigger_cron_job",
    )
    .router("cron")
    .params(&[
        Param::new("job_id", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
    ]),
    Route::new("POST", "/api/cron/jobs/{job_id}/cancel", "cancel_cron_job")
        .router("cron")
        .params(&[
            Param::new("job_id", Kind::Str, true),
            Param::new("profile", Kind::Str, false),
        ]),
    Route::new("DELETE", "/api/cron/jobs/{job_id}", "delete_cron_job")
        .router("cron")
        .params(&[
            Param::new("job_id", Kind::Str, true),
            Param::new("profile", Kind::Str, false),
            Param::new("undo_session", Kind::Str, false),
        ]),
    Route::new("POST", "/api/cron/fire", "cron_fire_webhook").router("cron"),
    Route::new("GET", "/api/cron/blueprints", "list_cron_blueprints")
        .router("cron")
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new(
        "POST",
        "/api/cron/blueprints/instantiate",
        "instantiate_blueprint",
    )
    .router("cron")
    .body("AutomationBlueprintInstantiate", true)
    .params(&[Param::new("profile", Kind::Str, false)]),
];

pub fn matches_labels_with_reason(value: &str) -> bool {
    matches!(value, "FAILED" | "CANCELLED" | "MISSED")
}

pub const ORDERED_OUTCOME_STATES: &[&str] = &["completed", "failed", "cancelled", "missed"];

crate::native::inputs::fields! {
    Body {
        fire_at,
    }
}

pub const OWNERSHIP_CLAIM_GRACE_SECONDS: f64 = 5.0;
pub const SESSION_DOC_MATCH_SECONDS: f64 = 300.0;
pub const CRON_FIRE_RETRY_AFTER_SECONDS: usize = 60;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Existing {
        is_default_profile,
        name,
    }
}

crate::native::inputs::required! {
    Attempt {
        claimed_at,
        error,
        finished_at,
        id,
        status,
    }
    Doc {
        title,
    }
    Job {
        id,
    }
    Normalized {
        base_url,
        context_from,
        deliver,
        enabled_toolsets,
        failure_deliver,
    }
    Session {
        cron_execution_id,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Normalized {
        base_url ["base_url"],
        context_from ["context_from"],
        deliver ["deliver"],
        enabled_toolsets ["enabled_toolsets"],
        failure_deliver ["failure_deliver"],
    }
    Updates {
        context_from ["context_from"],
        skill ["skill"],
        skills ["skills"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Job {
        id_or_job_id ["id", "job_id"],
    }
    Session {
        ended_at_or_last_active ["ended_at", "last_active"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Attempt {
        delivery_outcome,
    }
    Doc {
        started_at || 0,
    }
    Entry {
        fields => [],
    }
    Inflight {
        claimed_at,
        id,
    }
    Item {
        name || "",
    }
    Job {
        enabled => true,
        id,
        is_default_profile,
        job_id,
        last_error || "",
        last_run_at,
        last_status || "",
        state,
    }
    Refreshed {
        last_run_at,
    }
    Row {
        name,
        status || "",
    }
    Session {
        cron_execution_id,
        cron_job_id,
        ended_at,
        id,
        last_active,
        source,
        started_at || 0,
        title || "",
    }
    Updates {
        context_from,
    }
}

crate::native::inputs::edits! {
    Spec {
        pop_origin remove ["origin"] => null,
    }
}

crate::native::inputs::assign! {
    Effective {
        set_skill ["skill"] => null,
    }
    Entry {
        set_prefill ["prefill"],
    }
    Normalized {
        set_base_url ["base_url"],
        set_context_from ["context_from"],
        set_deliver ["deliver"],
        set_enabled_toolsets ["enabled_toolsets"],
        set_failure_deliver ["failure_deliver"],
    }
    Outcome {
        set_delivery_outcome ["delivery_outcome"],
    }
    Row {
        set_title ["title"],
    }
}

crate::native::inputs::checks! {
    Job {
        state_is_paused ["state"] eq => "paused",
    }
    Session {
        ended_at_is_not_null ["ended_at"] ne => null,
        has_cron_execution_id ["cron_execution_id"] truthy,
        source_is_not_cron ["source"] ne => "cron",
    }
}

crate::native::inputs::normalized! {
    Job {
        last_error_strip ["last_error"] trim true true => "",
        last_status_strip ["last_status"] trim true true => "",
    }
    Row {
        error_strip ["error"] trim true true => "",
    }
}
