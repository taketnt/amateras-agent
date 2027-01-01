use crate::hermes_cli::web_server::{Kind, Param, Route};
pub const ROUTER: &[Route] = &[
    Route::new(
        "GET",
        "/api/gateway/migrate/backends/plan",
        "backend_migration_plan",
    )
    .router("backend_migration")
    .params(&[
        Param::new("address", Kind::Str, false),
        Param::new("keep_webapp_address", Kind::Bool, false).fallback("false"),
        Param::new("force_interrupt", Kind::Bool, false).fallback("false"),
        Param::new("profile", Kind::Str, false),
    ]),
    Route::new(
        "POST",
        "/api/gateway/migrate/backends/apply",
        "backend_migration_apply",
    )
    .router("backend_migration")
    .body("ApplyBody", false)
    .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new(
        "POST",
        "/api/gateway/migrate/backends/restore",
        "backend_migration_restore",
    )
    .router("backend_migration")
    .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new(
        "GET",
        "/api/gateway/migrate/backends/status",
        "backend_migration_status",
    )
    .router("backend_migration")
    .params(&[Param::new("profile", Kind::Str, false)]),
];

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    pub struct Target {
        home: std::path::PathBuf,
        profile: Option<String>,
        requested: Option<String>,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    pub struct Launch {
        pid: i64,
        outcome: String,
        exit_code: Option<i64>,
        message: String => "",
    }
}

crate::native::failure::named! {
    UnknownProfile: ["Exception"],
}

pub const ORDERED_BACKEND_FIELDS: &[&str] = &[
    "supervisor",
    "unit",
    "scope",
    "pid",
    "unit_file_state",
    "was_active",
];

pub const ORDERED_REPORT_FIELDS: &[&str] = &[
    "supervisor",
    "running",
    "pid",
    "unit",
    "scope",
    "state",
    "this_home",
    "not_applied",
    "notes",
];

pub const ORDERED_ROLLBACK_SUFFIXES: &[&str] = &["; rolled back", "; rollback incomplete"];

crate::native::inputs::fields! {
    Payload {
        manual_steps || [],
        refused,
    }
}

pub const LOG_TAIL_LINES: usize = 40;
pub const SCAN_TTL_SECONDS: f64 = 300.0;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Raw {
        old_backend || null,
        unsupported || [],
    }
    Report {
        confirmed,
        error,
        message || "",
        outcome,
    }
}

crate::native::inputs::required! {
    Fresh {
        unsupported,
    }
    Payload {
        message,
        state,
    }
    View {
        unsupported,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Data {
        log ["log"],
        mode ["mode"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Data {
        error,
        log,
    }
    View {
        new_address,
        old_address,
    }
}

crate::native::inputs::assign! {
    Payload {
        set_manual_steps ["manual_steps"],
    }
    Raw {
        set_found ["found"],
        set_old_backend ["old_backend"],
        set_text ["text"],
        set_unsupported ["unsupported"],
    }
}

crate::native::inputs::checks! {
    Data {
        error_is_manifest_unreadable ["error"] eq => "manifest_unreadable",
    }
    Report {
        confirmed_is_true ["confirmed"] eq => true,
        error_is_manifest_unreadable ["error"] eq => "manifest_unreadable",
        outcome_is_refused ["outcome"] eq => "refused",
    }
}
