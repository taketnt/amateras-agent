use crate::hermes_cli::web_server::{Kind, Param, Route};
pub const ROUTER: &[Route] = &[
    Route::new("GET", "/login", "login_page").router("auth"),
    Route::new("GET", "/api/auth/providers", "api_auth_providers").router("auth"),
    Route::new("GET", "/auth/login", "auth_login")
        .router("auth")
        .params(&[
            Param::new("provider", Kind::Str, true),
            Param::new("next", Kind::Str, false).fallback(""),
        ]),
    Route::new("GET", "/auth/native/authorize", "auth_native_authorize")
        .router("auth")
        .params(&[
            Param::new("provider", Kind::Str, false).fallback(""),
            Param::new("code_challenge", Kind::Str, false).fallback(""),
            Param::new("code_challenge_method", Kind::Str, false).fallback(""),
            Param::new("redirect_uri", Kind::Str, false).fallback(""),
            Param::new("state", Kind::Str, false).fallback(""),
        ]),
    Route::new("GET", "/auth/callback", "auth_callback")
        .router("auth")
        .params(&[
            Param::new("code", Kind::Str, false).fallback(""),
            Param::new("state", Kind::Str, false).fallback(""),
            Param::new("error", Kind::Str, false).fallback(""),
            Param::new("error_description", Kind::Str, false).fallback(""),
        ]),
    Route::new("POST", "/auth/password-login", "auth_password_login")
        .router("auth")
        .body("_PasswordLoginBody", true),
    Route::new("POST", "/auth/logout", "auth_logout").router("auth"),
    Route::new("GET", "/api/auth/me", "api_auth_me").router("auth"),
    Route::new("POST", "/api/auth/ws-ticket", "api_auth_ws_ticket").router("auth"),
    Route::new("POST", "/auth/native/token", "auth_native_token")
        .router("auth")
        .body("_NativeTokenBody", true),
    Route::new("POST", "/auth/native/logout", "auth_native_logout")
        .router("auth")
        .body("_NativeLogoutBody", true),
    Route::new("POST", "/auth/native/refresh", "auth_native_refresh")
        .router("auth")
        .body("_NativeRefreshBody", true),
];
