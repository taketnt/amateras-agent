use crate::hermes_cli::web_server::{Kind, Param, Route};
pub const ROUTER: &[Route] =
    &[
        Route::new("GET", "/api/linear/issue", "linear_issue_preview_route").params(&[
            Param::new("workspace", Kind::Str, false),
            Param::new("identifier", Kind::Str, false),
            Param::new("profile", Kind::Str, false),
        ]),
    ];
