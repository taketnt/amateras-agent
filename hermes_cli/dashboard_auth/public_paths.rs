pub fn public_read(method: &str, path: &str) -> bool {
    method == "GET"
        && matches!(
            path,
            "/api/health"
                | "/api/status"
                | "/api/config/defaults"
                | "/api/config/schema"
                | "/api/model/info"
                | "/api/dashboard/themes"
                | "/api/dashboard/plugins"
        )
}
pub fn login_entry(method: &str, path: &str) -> bool {
    matches!(
        (method, path),
        (
            "GET",
            "/login"
                | "/api/auth/providers"
                | "/auth/login"
                | "/auth/native/authorize"
                | "/auth/callback"
        ) | (
            "POST",
            "/auth/password-login"
                | "/auth/native/token"
                | "/auth/native/refresh"
                | "/auth/native/logout"
        )
    )
}

pub fn anonymous(method: &str, path: &str) -> bool {
    public_read(method, path) || login_entry(method, path)
}
