//! Launch-surface routing. Visibility never grants request authentication.
#[derive(Clone, Copy, Default, Debug)]
pub struct AppState<'a> {
    pub ui_surface: Option<&'a str>,
    pub gateway_runner: bool,
    pub auth_required: bool,
}

#[derive(Clone, Copy, Default, Debug, Eq, PartialEq)]
pub struct SurfacePolicy {
    pub serves_spa: bool,
    pub html_token: bool,
    pub host_terminal: bool,
    pub launch_link: bool,
    pub gateway_ticket: bool,
    pub own_origin_cookie_writes: bool,
    pub web_access: bool,
    pub browser_files: bool,
    pub desktop_plugins: bool,
    pub ui_preferences: bool,
    pub client_direct_voice: bool,
    pub gateway_connections: bool,
}

pub fn surface<'a>(state: &AppState<'a>) -> &'a str {
    state
        .ui_surface
        .filter(|s| !s.is_empty())
        .unwrap_or(if state.gateway_runner {
            "gateway"
        } else {
            "dashboard"
        })
}

/// Do not expose provider credentials or embed session secrets into browser HTML.
pub fn policy(state: &AppState<'_>) -> SurfacePolicy {
    match surface(state) {
        "serve" => SurfacePolicy {
            host_terminal: true,
            ..Default::default()
        },
        "dashboard" => SurfacePolicy {
            serves_spa: true,
            launch_link: true,
            own_origin_cookie_writes: true,
            ..Default::default()
        },
        "gateway" => SurfacePolicy {
            serves_spa: true,
            host_terminal: true,
            web_access: true,
            ..Default::default()
        },
        "webapp" => SurfacePolicy {
            serves_spa: true,
            host_terminal: true,
            launch_link: true,
            gateway_ticket: true,
            own_origin_cookie_writes: true,
            web_access: true,
            browser_files: true,
            desktop_plugins: true,
            ui_preferences: true,
            gateway_connections: true,
            ..Default::default()
        },
        _ => SurfacePolicy::default(),
    }
}

pub fn route_on(state: &AppState<'_>, field: &str) -> Result<(), u16> {
    let p = policy(state);
    let visible = match field {
        "serves_spa" => p.serves_spa,
        "html_token" => p.html_token,
        "host_terminal" => p.host_terminal,
        "launch_link" => p.launch_link,
        "gateway_ticket" => p.gateway_ticket,
        "own_origin_cookie_writes" => p.own_origin_cookie_writes,
        "web_access" => p.web_access,
        "browser_files" => p.browser_files,
        "desktop_plugins" => p.desktop_plugins,
        "ui_preferences" => p.ui_preferences,
        "client_direct_voice" => p.client_direct_voice,
        "gateway_connections" => p.gateway_connections,
        _ => false,
    };
    visible.then_some(()).ok_or(404)
}

pub fn private_launch(state: &AppState<'_>) -> bool {
    policy(state).launch_link && !state.auth_required
}

impl AppState<'_> {
    pub fn visible(&self, route: &super::web_server::Route) -> bool {
        route.surface.is_empty() || route_on(self, route.surface).is_ok()
    }
    pub fn http_routes(&self) -> impl Iterator<Item = &'static super::web_server::Route> + '_ {
        super::web_server::routes().filter(|r| r.method != "WEBSOCKET" && self.visible(r))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn surface_selection_visibility_and_private_launch_are_separate() {
        let mut state = AppState::default();
        assert_eq!(surface(&state), "dashboard");
        assert!(private_launch(&state));
        assert_eq!(route_on(&state, "host_terminal"), Err(404));
        state.gateway_runner = true;
        assert_eq!(surface(&state), "gateway");
        assert!(!private_launch(&state));
        assert!(route_on(&state, "web_access").is_ok());
        state.ui_surface = Some("webapp");
        state.auth_required = true;
        assert!(route_on(&state, "browser_files").is_ok());
        assert!(!private_launch(&state));
        state.ui_surface = Some("unknown");
        assert_eq!(route_on(&state, "web_access"), Err(404));
        for name in ["serve", "webapp", "dashboard", "gateway"] {
            state.ui_surface = Some(name);
            assert!(!policy(&state).client_direct_voice && !policy(&state).html_token);
        }
    }
}
