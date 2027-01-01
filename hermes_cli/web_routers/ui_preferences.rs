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

use crate::hermes_cli::{
    dashboard_auth::base::Source,
    ui_preferences::{self, Changes, WriteError},
    web_deps::{Host, Invocation},
    web_models,
};
use serde_json::Value;
use std::path::PathBuf;

/// The path is selected by the serving machine. A preference key, query
/// parameter or remote profile can never redirect a write.
pub struct Preferences {
    path: PathBuf,
}
impl Preferences {
    pub fn new(path: PathBuf) -> Self {
        Self { path }
    }
    pub fn local() -> Result<Self, u16> {
        ui_preferences::store_path(None)
            .map(Self::new)
            .map_err(|_| 503)
    }
    pub fn get(&self) -> Result<Value, u16> {
        ui_preferences::read_preferences(&self.path)
            .map(|s| s.response())
            .map_err(|_| 503)
    }
    pub fn patch(&self, body: &Value) -> Result<Value, u16> {
        web_models::validate("PreferencesPatch", body).map_err(|_| 422u16)?;
        let fields = |key: &str| -> Result<Changes, u16> {
            body.get(key)
                .map(|raw| serde_json::from_value(raw.clone()).map_err(|_| 422u16))
                .transpose()
                .map(Option::unwrap_or_default)
        };
        ui_preferences::write_preferences(
            &self.path,
            &fields("values")?,
            &fields("bases")?,
            body["seed"] == true,
        )
        .map(|s| s.response())
        .map_err(|e| match e {
            WriteError::Busy => 503,
            WriteError::Invalid(_) => 400,
        })
    }
}

impl Host for Preferences {
    fn authorize(&self, call: &Invocation<'_>) -> bool {
        let route = call.request.route;
        route.pattern == "/api/ui-preferences"
            && matches!(
                route.operation,
                "get_ui_preferences" | "patch_ui_preferences"
            )
            && call.principal.is_some_and(|p| {
                p.valid() && matches!(p.source, Source::Session | Source::Native | Source::Bearer)
            })
    }
    fn invoke(&self, call: Invocation<'_>) -> Result<Value, u16> {
        if !self.authorize(&call) {
            return Err(403);
        }
        match call.request.route.operation {
            "get_ui_preferences" => self.get(),
            "patch_ui_preferences" => self.patch(call.json.ok_or(422u16)?),
            _ => Err(404),
        }
    }
}
