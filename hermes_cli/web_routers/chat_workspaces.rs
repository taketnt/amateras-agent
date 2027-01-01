use crate::hermes_cli::web_server::{Kind, Param, Route};
pub const ROUTER: &[Route] = &[
    Route::new("GET", "/api/chat/workspaces", "get_chat_workspaces")
        .router("chat_workspaces")
        .params(&[
            Param::new("profile", Kind::Str, false),
            Param::new("scan", Kind::Bool, false).fallback("false"),
        ]),
];

crate::native::inputs::required! {
    Policy {
        enabled,
    }
}
