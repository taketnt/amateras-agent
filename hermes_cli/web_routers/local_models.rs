use crate::hermes_cli::web_server::{Kind, Param, Route};
pub const ROUTER: &[Route] =
    &[
        Route::new("GET", "/api/local-models/status", "local_models_status").params(&[Param::new(
            "profile",
            Kind::Str,
            false,
        )]),
        Route::new("GET", "/api/local-models/hardware", "local_models_hardware")
            .params(&[Param::new("profile", Kind::Str, false)]),
        Route::new("GET", "/api/local-models/catalog", "local_models_catalog")
            .params(&[Param::new("profile", Kind::Str, false)]),
        Route::new(
            "POST",
            "/api/local-models/runtime/install",
            "local_models_runtime_install",
        )
        .body("RuntimeInstallBody", true)
        .params(&[Param::new("profile", Kind::Str, false)]),
        Route::new(
            "POST",
            "/api/local-models/download",
            "local_models_download",
        )
        .body("ModelDownloadBody", true)
        .params(&[Param::new("profile", Kind::Str, false)]),
        Route::new(
            "POST",
            "/api/local-models/download/pause",
            "local_models_download_pause",
        )
        .body("JobIdBody", true),
        Route::new(
            "POST",
            "/api/local-models/download/resume",
            "local_models_download_resume",
        )
        .body("JobIdBody", true),
        Route::new(
            "DELETE",
            "/api/local-models/models/{model_id}",
            "local_models_delete",
        )
        .params(&[Param::new("model_id", Kind::Str, true)]),
        Route::new(
            "POST",
            "/api/local-models/quickstart",
            "local_models_quickstart",
        )
        .body("QuickstartBody", true)
        .params(&[Param::new("profile", Kind::Str, false)]),
        Route::new("POST", "/api/local-models/server", "local_models_server")
            .body("ServerActionBody", true)
            .params(&[Param::new("profile", Kind::Str, false)]),
        Route::new("POST", "/api/local-models/eject", "local_models_eject")
            .body("ModelEjectBody", true),
        Route::new(
            "POST",
            "/api/local-models/activate",
            "local_models_activate",
        )
        .body("ModelActivateBody", true)
        .params(&[Param::new("profile", Kind::Str, false)]),
        Route::new("GET", "/api/local-models/jobs", "local_models_jobs"),
        Route::new("GET", "/api/local-models/jobs/{job_id}", "local_models_job")
            .params(&[Param::new("job_id", Kind::Str, true)]),
        Route::new("GET", "/api/local-models/search", "local_models_search").params(&[
            Param::new("q", Kind::Str, true),
            Param::new("limit", Kind::Int, false),
        ]),
        Route::new(
            "GET",
            "/api/local-models/search/files",
            "local_models_search_files",
        )
        .params(&[Param::new("repo", Kind::Str, true)]),
        Route::new(
            "POST",
            "/api/local-models/download-browsed",
            "local_models_download_browsed",
        )
        .body("BrowsedDownloadBody", true)
        .params(&[Param::new("profile", Kind::Str, false)]),
        Route::new(
            "POST",
            "/api/local-models/sideload",
            "local_models_sideload",
        )
        .body("SideloadBody", true)
        .params(&[Param::new("profile", Kind::Str, false)]),
    ];
