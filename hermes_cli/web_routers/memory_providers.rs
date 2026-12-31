use crate::hermes_cli::web_server::{Kind, Param, Route};
pub const ROUTER: &[Route] = &[
    Route::new(
        "GET",
        "/api/memory/providers/{name}/config",
        "get_memory_provider_config",
    )
    .params(&[
        Param::new("name", Kind::Str, true),
        Param::new("surface", Kind::Str, false),
        Param::new("profile", Kind::Str, false),
    ]),
    Route::new(
        "POST",
        "/api/memory/providers/{name}/setup",
        "setup_memory_provider",
    )
    .body("MemoryProviderSetupRequest", true)
    .params(&[
        Param::new("name", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
    ]),
    Route::new(
        "PUT",
        "/api/memory/providers/{name}/config",
        "update_memory_provider_config",
    )
    .body("MemoryProviderConfigUpdate", true)
    .params(&[
        Param::new("name", Kind::Str, true),
        Param::new("surface", Kind::Str, false),
        Param::new("profile", Kind::Str, false),
    ]),
];
