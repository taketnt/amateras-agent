use crate::hermes_cli::web_server::{Kind, Param, Route};
pub const ROUTER: &[Route] = &[
    Route::new("GET", "/api/providers/oauth", "list_oauth_providers").params(&[Param::new(
        "profile",
        Kind::Str,
        false,
    )]),
    Route::new(
        "DELETE",
        "/api/providers/oauth/{provider_id}",
        "disconnect_oauth_provider",
    )
    .params(&[
        Param::new("provider_id", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
        Param::new("mode", Kind::Str, false),
        Param::new("sub", Kind::Str, false),
    ]),
    Route::new(
        "POST",
        "/api/providers/oauth/{provider_id}/start",
        "start_oauth_login",
    )
    .body("OAuthStartBody", false)
    .params(&[
        Param::new("provider_id", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
    ]),
    Route::new(
        "POST",
        "/api/providers/oauth/{provider_id}/submit",
        "submit_oauth_code",
    )
    .body("OAuthSubmitBody", true)
    .params(&[
        Param::new("provider_id", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
    ]),
    Route::new(
        "GET",
        "/api/providers/oauth/{provider_id}/poll/{session_id}",
        "poll_oauth_session",
    )
    .params(&[
        Param::new("provider_id", Kind::Str, true),
        Param::new("session_id", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
        Param::new("wait", Kind::Float, false),
    ]),
    Route::new(
        "DELETE",
        "/api/providers/oauth/sessions/{session_id}",
        "cancel_oauth_session",
    )
    .params(&[
        Param::new("session_id", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
    ]),
    Route::new(
        "GET",
        "/api/providers/oauth/{provider_id}/accounts",
        "list_cli_login_accounts",
    )
    .params(&[
        Param::new("provider_id", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
    ]),
    Route::new(
        "DELETE",
        "/api/providers/oauth/{provider_id}/accounts/{entry_id}",
        "remove_cli_login_account",
    )
    .params(&[
        Param::new("provider_id", Kind::Str, true),
        Param::new("entry_id", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
    ]),
];
