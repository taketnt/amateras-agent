use crate::hermes_cli::web_server::{Kind, Param, Route};
pub const ROUTER: &[Route] = &[
    Route::new(
        "GET",
        "/api/memory/providers/{name}/config",
        "get_memory_provider_config",
    )
    .router("memory_providers")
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
    .router("memory_providers")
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
    .router("memory_providers")
    .body("MemoryProviderConfigUpdate", true)
    .params(&[
        Param::new("name", Kind::Str, true),
        Param::new("surface", Kind::Str, false),
        Param::new("profile", Kind::Str, false),
    ]),
];

crate::hermes_cli::config::readers! {
    Config {
        memory,
    }
    MemoryConfig {
        provider,
    }
}

crate::native::patterns::compiled!(
    MEMORY_PROVIDER_NAME_PATTERN,
    r#"\A(?:^[A-Za-z0-9][A-Za-z0-9_-]{0,63}$)\z"#
);

crate::native::inputs::fields! {
    Kwargs {
        shell,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Field {
        maximum,
        minimum,
        options => [],
        url => "",
    }
}

crate::native::inputs::required! {
    Field {
        key,
        kind,
    }
    Opt {
        value,
    }
    Result {
        status,
    }
    Row {
        name,
    }
    Setup {
        external_dependencies,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Config {
        memory,
    }
    Dep {
        check || "",
        install || "",
        name || "dependency",
    }
    Field {
        env_key ["_env_key"],
    }
    MemoryConfig {
        provider,
    }
    Stored {
        placeholders || {},
        values || {},
    }
}

crate::native::inputs::assign! {
    Entry {
        set_is_set ["is_set"],
        set_options ["options"],
        set_placeholder ["placeholder"],
        set_value ["value"],
    }
    MemoryConfig {
        set_provider ["provider"],
    }
}
