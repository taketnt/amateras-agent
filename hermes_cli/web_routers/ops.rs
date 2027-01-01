use crate::hermes_cli::web_server::{Kind, Param, Route};
pub const ROUTER: &[Route] = &[
    Route::new("GET", "/api/pairing", "list_pairing")
        .router("ops")
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("POST", "/api/pairing/approve", "approve_pairing")
        .router("ops")
        .body("PairingApprove", true),
    Route::new("POST", "/api/pairing/revoke", "revoke_pairing")
        .router("ops")
        .body("PairingRevoke", true),
    Route::new(
        "POST",
        "/api/pairing/clear-pending",
        "clear_pending_pairing",
    )
    .router("ops")
    .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("GET", "/api/webhooks", "list_webhooks")
        .router("ops")
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("POST", "/api/webhooks/enable", "enable_webhooks")
        .router("ops")
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("POST", "/api/webhooks", "create_webhook")
        .router("ops")
        .body("WebhookCreate", true)
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("DELETE", "/api/webhooks/{name}", "delete_webhook")
        .router("ops")
        .params(&[
            Param::new("name", Kind::Str, true),
            Param::new("profile", Kind::Str, false),
        ]),
    Route::new("PUT", "/api/webhooks/{name}/enabled", "set_webhook_enabled")
        .router("ops")
        .body("WebhookEnabledToggle", true)
        .params(&[
            Param::new("name", Kind::Str, true),
            Param::new("profile", Kind::Str, false),
        ]),
    Route::new("POST", "/api/gateway/start", "start_gateway")
        .router("ops")
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("POST", "/api/gateway/stop", "stop_gateway")
        .router("ops")
        .params(&[
            Param::new("profile", Kind::Str, false),
            Param::new("interrupt", Kind::Bool, false).fallback("false"),
        ]),
    Route::new("GET", "/api/credentials/pool", "list_credential_pool")
        .router("ops")
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("POST", "/api/credentials/pool", "add_credential_pool_entry")
        .router("ops")
        .body("CredentialPoolAdd", true)
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new(
        "DELETE",
        "/api/credentials/pool/{provider}/{index}",
        "remove_credential_pool_entry",
    )
    .router("ops")
    .params(&[
        Param::new("provider", Kind::Str, true),
        Param::new("index", Kind::Int, true),
        Param::new("profile", Kind::Str, false),
    ]),
    Route::new("GET", "/api/memory", "get_memory_status")
        .router("ops")
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("PUT", "/api/memory/provider", "set_memory_provider")
        .router("ops")
        .body("MemoryProviderSelect", true)
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("POST", "/api/memory/reset", "reset_memory")
        .router("ops")
        .body("MemoryReset", true)
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("POST", "/api/ops/doctor", "run_doctor")
        .router("ops")
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("POST", "/api/ops/security-audit", "run_security_audit")
        .router("ops")
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("POST", "/api/ops/backup", "run_backup")
        .router("ops")
        .body("BackupRequest", true)
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new(
        "GET",
        "/api/ops/backup/download",
        "download_dashboard_backup",
    )
    .router("ops")
    .params(&[
        Param::new("archive", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
    ]),
    Route::new("POST", "/api/ops/import", "run_import")
        .router("ops")
        .body("ImportRequest", true)
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("POST", "/api/ops/import-upload", "run_import_upload")
        .router("ops")
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("GET", "/api/ops/hooks", "list_hooks")
        .router("ops")
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("POST", "/api/ops/hooks", "create_hook")
        .router("ops")
        .body("HookCreate", true)
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("DELETE", "/api/ops/hooks", "delete_hook")
        .router("ops")
        .body("HookDelete", true)
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("GET", "/api/ops/checkpoints", "list_checkpoints")
        .router("ops")
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("POST", "/api/ops/checkpoints/prune", "prune_checkpoints")
        .router("ops")
        .params(&[Param::new("profile", Kind::Str, false)]),
];

crate::hermes_cli::config::readers! {
    Cfg {
        memory,
        hooks,
    }
}

pub fn matches_form_true(value: &str) -> bool {
    matches!(value, "1" | "true" | "on" | "yes")
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Route {
        created_at,
        deliver => "log",
        deliver_only,
        description => "",
        enabled => true,
        events || [],
        prompt => "",
        script => "",
        skills || [],
    }
}

crate::native::inputs::required! {
    Cfg {
        memory,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cfg {
        hooks,
        memory,
    }
    Form {
        file,
        force || "",
        request_key,
    }
    Mem {
        provider,
    }
    Started {
        replayed,
    }
}

crate::native::inputs::edits! {
    Cfg {
        pop_hooks remove ["hooks"] => null,
    }
}

crate::native::inputs::assign! {
    Cfg {
        set_memory ["memory"] => {},
    }
    NewEntry {
        set_matcher ["matcher"],
        set_timeout ["timeout"],
    }
    Response {
        set_archive ["archive"],
    }
    Route {
        set_deliver_extra ["deliver_extra"],
        set_deliver_only ["deliver_only"] => true,
        set_script ["script"],
    }
}

crate::native::inputs::checks! {
    Started {
        has_replayed ["replayed"] truthy,
    }
}

crate::native::inputs::normalized! {
    Form {
        force_strip_lower ["force"] trim_lower true true => "",
    }
}
