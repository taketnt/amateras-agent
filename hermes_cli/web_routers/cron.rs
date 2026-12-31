use crate::hermes_cli::web_server::{Kind, Param, Route};
pub const ROUTER: &[Route] = &[
    Route::new("GET", "/api/cron/jobs", "list_cron_jobs").params(&[Param::new(
        "profile",
        Kind::Str,
        false,
    )]),
    Route::new("GET", "/api/cron/jobs/{job_id}", "get_cron_job").params(&[
        Param::new("job_id", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
    ]),
    Route::new("GET", "/api/cron/jobs/{job_id}/runs", "list_cron_job_runs").params(&[
        Param::new("job_id", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
        Param::new("limit", Kind::Int, false),
    ]),
    Route::new("POST", "/api/cron/jobs", "create_cron_job")
        .body("CronJobCreate", true)
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new(
        "GET",
        "/api/cron/jobs/paused/{draft_id}",
        "paused_cron_target",
    )
    .params(&[
        Param::new("draft_id", Kind::Uuid, true),
        Param::new("profile", Kind::Str, true),
    ]),
    Route::new(
        "POST",
        "/api/cron/jobs/paused/{draft_id}",
        "create_paused_cron_job",
    )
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
    .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("PUT", "/api/cron/jobs/{job_id}", "update_cron_job")
        .body("CronJobUpdate", true)
        .params(&[
            Param::new("job_id", Kind::Str, true),
            Param::new("profile", Kind::Str, false),
        ]),
    Route::new("POST", "/api/cron/jobs/{job_id}/pause", "pause_cron_job").params(&[
        Param::new("job_id", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
    ]),
    Route::new("POST", "/api/cron/jobs/{job_id}/resume", "resume_cron_job").params(&[
        Param::new("job_id", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
    ]),
    Route::new(
        "POST",
        "/api/cron/jobs/{job_id}/trigger",
        "trigger_cron_job",
    )
    .params(&[
        Param::new("job_id", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
    ]),
    Route::new("POST", "/api/cron/jobs/{job_id}/cancel", "cancel_cron_job").params(&[
        Param::new("job_id", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
    ]),
    Route::new("DELETE", "/api/cron/jobs/{job_id}", "delete_cron_job").params(&[
        Param::new("job_id", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
        Param::new("undo_session", Kind::Str, false),
    ]),
    Route::new("POST", "/api/cron/fire", "cron_fire_webhook"),
    Route::new("GET", "/api/cron/blueprints", "list_cron_blueprints").params(&[Param::new(
        "profile",
        Kind::Str,
        false,
    )]),
    Route::new(
        "POST",
        "/api/cron/blueprints/instantiate",
        "instantiate_blueprint",
    )
    .body("AutomationBlueprintInstantiate", true)
    .params(&[Param::new("profile", Kind::Str, false)]),
];
