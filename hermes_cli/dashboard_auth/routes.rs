use crate::hermes_cli::web_server::{Kind, Param, Route};
pub const ROUTER: &[Route] = &[
    Route::new("GET", "/login", "login_page"),
    Route::new("GET", "/api/auth/providers", "api_auth_providers"),
    Route::new("GET", "/auth/login", "auth_login").params(&[
        Param::new("provider", Kind::Str, true),
        Param::new("next", Kind::Str, false),
    ]),
    Route::new("GET", "/auth/native/authorize", "auth_native_authorize").params(&[
        Param::new("provider", Kind::Str, false),
        Param::new("code_challenge", Kind::Str, false),
        Param::new("code_challenge_method", Kind::Str, false),
        Param::new("redirect_uri", Kind::Str, false),
        Param::new("state", Kind::Str, false),
    ]),
    Route::new("GET", "/auth/callback", "auth_callback").params(&[
        Param::new("code", Kind::Str, false),
        Param::new("state", Kind::Str, false),
        Param::new("error", Kind::Str, false),
        Param::new("error_description", Kind::Str, false),
    ]),
    Route::new("POST", "/auth/password-login", "auth_password_login")
        .body("_PasswordLoginBody", true),
    Route::new("POST", "/auth/logout", "auth_logout"),
    Route::new("GET", "/api/auth/me", "api_auth_me"),
    Route::new("POST", "/api/auth/ws-ticket", "api_auth_ws_ticket"),
    Route::new("POST", "/auth/native/token", "auth_native_token").body("_NativeTokenBody", true),
    Route::new("POST", "/auth/native/logout", "auth_native_logout").body("_NativeLogoutBody", true),
    Route::new("POST", "/auth/native/refresh", "auth_native_refresh")
        .body("_NativeRefreshBody", true),
];
