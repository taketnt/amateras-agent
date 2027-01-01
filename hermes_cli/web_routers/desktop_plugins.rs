use crate::hermes_cli::web_server::{Kind, Param, Route};
pub const ROUTER: &[Route] = &[
    Route::new(
        "GET",
        "/api/desktop-plugins/root",
        "desktop_plugins_root_route",
    )
    .router("desktop_plugins")
    .surface("desktop_plugins"),
    Route::new(
        "POST",
        "/api/desktop-plugins/reconcile",
        "reconcile_desktop_plugins",
    )
    .router("desktop_plugins")
    .surface("desktop_plugins"),
    Route::new(
        "POST",
        "/api/desktop-plugins/adopt",
        "adopt_desktop_plugin_half",
    )
    .router("desktop_plugins")
    .surface("desktop_plugins")
    .body("AdoptDesktopHalf", true),
    Route::new("GET", "/api/desktop-plugins/list", "list_desktop_plugins")
        .router("desktop_plugins")
        .surface("desktop_plugins")
        .params(&[Param::new("path", Kind::Str, true)]),
    Route::new(
        "GET",
        "/api/desktop-plugins/read",
        "read_desktop_plugin_file",
    )
    .router("desktop_plugins")
    .surface("desktop_plugins")
    .params(&[Param::new("path", Kind::Str, true)]),
];

pub const PLUGIN_SOURCE_MAX_BYTES: usize = 16 * 1024 * 1024;
