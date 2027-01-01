use crate::hermes_cli::web_server::{Kind, Param, Route};
pub const ROUTER: &[Route] = &[
    Route::new("GET", "/api/local-models/status", "local_models_status")
        .router("local_models")
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("GET", "/api/local-models/hardware", "local_models_hardware")
        .router("local_models")
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("GET", "/api/local-models/catalog", "local_models_catalog")
        .router("local_models")
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new(
        "POST",
        "/api/local-models/runtime/install",
        "local_models_runtime_install",
    )
    .router("local_models")
    .body("RuntimeInstallBody", true)
    .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new(
        "POST",
        "/api/local-models/download",
        "local_models_download",
    )
    .router("local_models")
    .body("ModelDownloadBody", true)
    .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new(
        "POST",
        "/api/local-models/download/pause",
        "local_models_download_pause",
    )
    .router("local_models")
    .body("JobIdBody", true),
    Route::new(
        "POST",
        "/api/local-models/download/resume",
        "local_models_download_resume",
    )
    .router("local_models")
    .body("JobIdBody", true),
    Route::new(
        "DELETE",
        "/api/local-models/models/{model_id}",
        "local_models_delete",
    )
    .router("local_models")
    .params(&[Param::new("model_id", Kind::Str, true)]),
    Route::new(
        "POST",
        "/api/local-models/quickstart",
        "local_models_quickstart",
    )
    .router("local_models")
    .body("QuickstartBody", true)
    .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("POST", "/api/local-models/server", "local_models_server")
        .router("local_models")
        .body("ServerActionBody", true)
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("POST", "/api/local-models/eject", "local_models_eject")
        .router("local_models")
        .body("ModelEjectBody", true),
    Route::new(
        "POST",
        "/api/local-models/activate",
        "local_models_activate",
    )
    .router("local_models")
    .body("ModelActivateBody", true)
    .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("GET", "/api/local-models/jobs", "local_models_jobs").router("local_models"),
    Route::new("GET", "/api/local-models/jobs/{job_id}", "local_models_job")
        .router("local_models")
        .params(&[Param::new("job_id", Kind::Str, true)]),
    Route::new("GET", "/api/local-models/search", "local_models_search")
        .router("local_models")
        .params(&[
            Param::new("q", Kind::Str, true),
            Param::new("limit", Kind::Int, false).fallback("20"),
        ]),
    Route::new(
        "GET",
        "/api/local-models/search/files",
        "local_models_search_files",
    )
    .router("local_models")
    .params(&[Param::new("repo", Kind::Str, true)]),
    Route::new(
        "POST",
        "/api/local-models/download-browsed",
        "local_models_download_browsed",
    )
    .router("local_models")
    .body("BrowsedDownloadBody", true)
    .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new(
        "POST",
        "/api/local-models/sideload",
        "local_models_sideload",
    )
    .router("local_models")
    .body("SideloadBody", true)
    .params(&[Param::new("profile", Kind::Str, false)]),
];

crate::hermes_cli::config::readers! {
    Config {
        local_runtime,
        local_runtime_enabled ["local_runtime", "enabled"],
    }
}

pub fn matches_download_phases(value: &str) -> bool {
    matches!(
        value,
        "starting" | "installing-runtime" | "downloading-runtime" | "downloading"
    )
}

pub fn matches_llamacpp_providers(value: &str) -> bool {
    matches!(value, "llamacpp" | "llama.cpp" | "llama-cpp")
}

pub const RATE_WINDOW: f64 = 8.0;
pub const RATE_MIN_ELAPSED: f64 = 0.5;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Config {
        local_runtime || {},
    }
    ModelSection {
        default_field ["default"],
        name || "",
        provider => "",
    }
    Section {
        enabled,
    }
}

crate::native::inputs::required! {
    Endpoint {
        base_url,
    }
    Job {
        job_id,
        phase,
        started_at,
        status,
    }
    Out {
        done_bytes,
        pause_requested,
        phase,
        status,
        total_bytes,
    }
    Owed {
        restart,
    }
    Query {
        gpu_name,
        gpu_util_percent,
        used_bytes,
    }
    Row {
        native_context_label,
        quant_reason,
        start_window_label,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Running {
        resume ["resume"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    ModelSection {
        default_or_name ["default", "name"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Data {
        data => [],
    }
    Job {
        phase,
        total_bytes,
    }
    Running {
        pause,
    }
}

crate::native::inputs::edits! {
    Config {
        setdefault_local_runtime insert ["local_runtime"] => {},
    }
    Job {
        pop_bytes_per_sec remove ["bytes_per_sec"] => null,
        pop_eta_seconds remove ["eta_seconds"] => null,
    }
    Out {
        pop_bytes_per_sec remove ["bytes_per_sec"] => null,
        pop_eta_seconds remove ["eta_seconds"] => null,
        pop_stop_generation remove ["_stop_generation"] => null,
    }
    Running {
        pop_samples remove ["samples"] => null,
    }
}

crate::native::inputs::assign! {
    Job {
        set_bytes_per_sec ["bytes_per_sec"],
        set_detail ["detail"],
        set_error ["error"],
        set_eta_seconds ["eta_seconds"],
        set_phase ["phase"],
        set_status ["status"],
        set_stop_generation ["_stop_generation"],
    }
    Out {
        set_can_pause ["can_pause"],
        set_can_resume ["can_resume"],
        set_pause_requested ["pause_requested"],
        set_percent ["percent"],
    }
    Owed {
        set_restart ["restart"],
    }
    Row {
        set_fit_summary ["fit_summary"],
    }
}

crate::native::inputs::normalized! {
    ModelSection {
        name_strip ["name"] trim false true => "",
        provider_strip_lower ["provider"] trim_lower true false => "",
    }
}
