use crate::hermes_cli::web_server::{Kind, Param, Route};
pub const ROUTER: &[Route] = &[
    Route::new("GET", "/api/ssh/ownership", "get_ssh_ownership").router("status"),
    Route::new("GET", "/api/health", "get_health").router("status"),
    Route::new("GET", "/api/host/identity", "get_host_identity").router("status"),
    Route::new("GET", "/api/health/idle", "get_health_idle").router("status"),
    Route::new("POST", "/api/health/retirement", "post_health_retirement").router("status"),
    Route::new("GET", "/api/status", "get_status")
        .router("status")
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("GET", "/api/system/stats", "get_system_stats").router("status"),
    Route::new("GET", "/api/curator", "get_curator_status")
        .router("status")
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("PUT", "/api/curator/paused", "set_curator_paused")
        .router("status")
        .body("CuratorPause", true)
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("POST", "/api/curator/run", "run_curator")
        .router("status")
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("GET", "/api/learning/graph", "get_learning_graph")
        .router("status")
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("GET", "/api/learning/node", "get_learning_node")
        .router("status")
        .params(&[
            Param::new("id", Kind::Str, true),
            Param::new("profile", Kind::Str, false),
        ]),
    Route::new("DELETE", "/api/learning/node", "delete_learning_node")
        .router("status")
        .body("LearningNodeRef", true)
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("PUT", "/api/learning/node", "update_learning_node")
        .router("status")
        .body("LearningNodeEdit", true)
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("POST", "/api/ops/prompt-size", "run_prompt_size")
        .router("status")
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("POST", "/api/ops/dump", "run_dump")
        .router("status")
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("POST", "/api/ops/config-migrate", "run_config_migrate")
        .router("status")
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("POST", "/api/ops/debug-share", "run_debug_share_endpoint")
        .router("status")
        .body("DebugShareRequest", false)
        .params(&[Param::new("profile", Kind::Str, false)]),
];
pub const LOGS_ROUTER: &[Route] = &[Route::new("GET", "/api/logs", "get_logs")
    .router("status")
    .params(&[
        Param::new("file", Kind::Str, false).fallback("agent"),
        Param::new("lines", Kind::Int, false).fallback("100"),
        Param::new("level", Kind::Str, false),
        Param::new("component", Kind::Str, false),
        Param::new("search", Kind::Str, false),
        Param::new("profile", Kind::Str, false),
    ])];

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new("AMATERAS_HOSTING", InputType::Text, None)]
};

crate::hermes_cli::config::readers! {
    TerminalCfg {
        backend,
    }
    Cfg {
        model,
    }
}

pub const ORDERED_HEALTHY_PLATFORM_STATES: &[&str] = &["connected", "running", "ok"];

pub const ORDERED_WEBAPP_SIGNED_OUT_STATUS_KEYS: &[&str] = &[
    "version",
    "release_date",
    "gateway_running",
    "gateway_state",
    "overall",
    "components",
    "auth_required",
    "auth_providers",
    "auth_flows",
    "peer_access",
    "bound_host",
    "auth_provider_issuers",
];

crate::native::inputs::fields! {
    Body {
        action,
    }
}

pub const STATUS_ACTIVE_SESSIONS_TIMEOUT: f64 = 0.75;
pub const STATUS_ACTIVE_SESSIONS_TTL: f64 = 10.0;
pub const GATEWAY_HEALTH_ROUTE_TIMEOUT: f64 = 1.0;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Runtime {
        exit_reason,
        gateway_state,
        platforms || {},
        updated_at,
    }
    TerminalCfg {
        backend || "local",
    }
    Value {
        state,
        status || "",
    }
}

crate::native::inputs::required! {
    Access {
        enabled,
        gateway,
        public_url,
    }
    Body {
        action,
    }
    Components {
        storage,
    }
    Gateway {
        gateway_platforms,
        gateway_running,
        gateway_state,
        runtime,
    }
    Move {
        state,
        url,
    }
    Topology {
        gateway_mode,
        profiles,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Value {
        state_or_status ["state", "status"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cfg {
        model,
    }
    Item {
        status,
    }
    RemoteHealthBody {
        gateway_state,
    }
    Res {
        ok,
    }
    StorageCheck {
        detail,
        status => "degraded",
    }
    Topology {
        multiplex_standalone_reason,
        parked_profiles => [],
        profile_platforms || {},
    }
}

crate::native::inputs::assign! {
    Components {
        set_platforms ["platforms"],
        set_storage ["storage"],
    }
    Gateway {
        set_gateway_platforms ["gateway_platforms"],
    }
    Info {
        set_cpu_percent ["cpu_percent"],
        set_disk ["disk"],
        set_load_avg ["load_avg"],
        set_memory ["memory"],
        set_process ["process"],
        set_psutil ["psutil"],
        set_uptime_seconds ["uptime_seconds"],
    }
    Status {
        set_components ["components"],
        set_config_file_tooling ["config_file_tooling"],
        set_config_unset ["config_unset"],
        set_fs_rename ["fs_rename"],
        set_fs_rename_pending ["fs_rename_pending"] => true,
        set_fts_rebuild ["fts_rebuild"],
        set_gateway_mode ["gateway_mode"],
        set_install_id ["install_id"],
        set_isolated_profile ["isolated_profile"],
        set_multiplex_standalone_reason ["multiplex_standalone_reason"],
        set_overall ["overall"],
        set_parked_profiles ["parked_profiles"],
        set_profiles ["profiles"],
        set_real_browser_profile ["real_browser_profile"],
        set_real_browser_profile_blocker ["real_browser_profile_blocker"],
        set_session_relay ["session_relay"],
        set_webapp_state ["webapp_state"],
        set_webapp_url ["webapp_url"],
    }
}

crate::native::inputs::checks! {
    Res {
        has_ok ["ok"] truthy,
    }
    StorageCheck {
        detail_is_corrupt ["detail"] eq => "corrupt",
    }
}

crate::native::inputs::normalized! {
    TerminalCfg {
        backend_strip_lower ["backend"] trim_lower true true => "local",
    }
    Value {
        status_lower ["status"] lower false true => "",
    }
}
