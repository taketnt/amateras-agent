use crate::hermes_cli::web_server::Route;
pub const ROUTER: &[Route] = &[
    Route::new("GET", "/api/ui-preferences", "get_ui_preferences")
        .router("ui_preferences")
        .surface("ui_preferences"),
    Route::new("PATCH", "/api/ui-preferences", "patch_ui_preferences")
        .router("ui_preferences")
        .surface("ui_preferences")
        .body("PreferencesPatch", true),
];
