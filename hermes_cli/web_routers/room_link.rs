use crate::hermes_cli::web_server::{Kind, Param, Route};
pub const ROUTER: &[Route] = &[
    Route::new("GET", "/api/room-link/{path:path}", "room_link_forward")
        .router("room_link")
        .params(&[Param::new("path", Kind::Str, true)]),
    Route::new("POST", "/api/room-link/{path:path}", "room_link_forward")
        .router("room_link")
        .params(&[Param::new("path", Kind::Str, true)]),
    Route::new("PUT", "/api/room-link/{path:path}", "room_link_forward")
        .router("room_link")
        .params(&[Param::new("path", Kind::Str, true)]),
    Route::new("PATCH", "/api/room-link/{path:path}", "room_link_forward")
        .router("room_link")
        .params(&[Param::new("path", Kind::Str, true)]),
    Route::new("DELETE", "/api/room-link/{path:path}", "room_link_forward")
        .router("room_link")
        .params(&[Param::new("path", Kind::Str, true)]),
];

pub fn allowed(method: &str, path: &str) -> bool {
    let path = path
        .strip_prefix("p/")
        .and_then(|p| p.split_once('/'))
        .map_or(path, |(_, rest)| rest);
    let routes = &[
        ("GET", "v1/room-members/capabilities"),
        ("POST", "v1/room-members/grants/refresh"),
        ("POST", "v1/room-members/grants/revoke"),
        ("POST", "v1/room-members/runs/close"),
        ("POST", "v1/runs"),
        ("GET", "v1/runs/*"),
        ("POST", "v1/runs/*/stop"),
        ("POST", "v1/runs/*/approval"),
        ("POST", "v1/runs/*/resolve-unknown"),
    ];
    routes
        .iter()
        .any(|(verb, pattern)| method == *verb && super::peer::matches_path(pattern, path))
}

pub const WAKE_SECONDS: f64 = 20.0;
