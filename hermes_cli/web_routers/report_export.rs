use crate::hermes_cli::web_server::{Kind, Param, Route};
pub const ROUTER: &[Route] = &[
    Route::new(
        "GET",
        "/api/fs/export-report/preflight",
        "export_report_preflight",
    )
    .router("report_export")
    .params(&[
        Param::new("path", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
        Param::new("session_id", Kind::Str, false),
    ]),
    Route::new("POST", "/api/fs/export-report", "export_report")
        .router("report_export")
        .body("ReportExportBody", true)
        .params(&[Param::new("profile", Kind::Str, false)]),
];

pub const TIMEOUT_SECONDS: usize = 300;

crate::native::inputs::required! {
    Plan {
        writes,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Plan {
        error || "report cannot be exported",
        ok,
        reads || [],
    }
    Preflight {
        unavailable_codes || {},
    }
    Result {
        error || "report cannot be exported",
        ok,
    }
}

crate::native::inputs::edits! {
    Result {
        pop_source remove ["source"] => null,
    }
}

crate::native::inputs::checks! {
    Plan {
        has_ok ["ok"] truthy,
    }
    Result {
        has_ok ["ok"] truthy,
    }
}
