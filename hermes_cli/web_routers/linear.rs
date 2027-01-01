use crate::hermes_cli::web_server::{Kind, Param, Route};
pub const ROUTER: &[Route] =
    &[
        Route::new("GET", "/api/linear/issue", "linear_issue_preview_route")
            .router("linear")
            .params(&[
                Param::new("workspace", Kind::Str, false).fallback(""),
                Param::new("identifier", Kind::Str, false).fallback(""),
                Param::new("profile", Kind::Str, false),
            ]),
    ];

pub const LINEAR_ISSUE_MAX_CONCURRENT: usize = 4;
