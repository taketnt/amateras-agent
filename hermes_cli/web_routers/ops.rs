use crate::hermes_cli::web_server::{Kind, Param, Route};
pub const ROUTER: &[Route] =
    &[
        Route::new("GET", "/api/pairing", "list_pairing").params(&[Param::new(
            "profile",
            Kind::Str,
            false,
        )]),
        Route::new("POST", "/api/pairing/approve", "approve_pairing").body("PairingApprove", true),
        Route::new("POST", "/api/pairing/revoke", "revoke_pairing").body("PairingRevoke", true),
        Route::new(
            "POST",
            "/api/pairing/clear-pending",
            "clear_pending_pairing",
        )
        .params(&[Param::new("profile", Kind::Str, false)]),
        Route::new("GET", "/api/webhooks", "list_webhooks").params(&[Param::new(
            "profile",
            Kind::Str,
            false,
        )]),
        Route::new("POST", "/api/webhooks/enable", "enable_webhooks").params(&[Param::new(
            "profile",
            Kind::Str,
            false,
        )]),
        Route::new("POST", "/api/webhooks", "create_webhook")
            .body("WebhookCreate", true)
            .params(&[Param::new("profile", Kind::Str, false)]),
        Route::new("DELETE", "/api/webhooks/{name}", "delete_webhook").params(&[
            Param::new("name", Kind::Str, true),
            Param::new("profile", Kind::Str, false),
        ]),
        Route::new("PUT", "/api/webhooks/{name}/enabled", "set_webhook_enabled")
            .body("WebhookEnabledToggle", true)
            .params(&[
                Param::new("name", Kind::Str, true),
                Param::new("profile", Kind::Str, false),
            ]),
        Route::new("POST", "/api/gateway/start", "start_gateway").params(&[Param::new(
            "profile",
            Kind::Str,
            false,
        )]),
        Route::new("POST", "/api/gateway/stop", "stop_gateway").params(&[
            Param::new("profile", Kind::Str, false),
            Param::new("interrupt", Kind::Bool, false),
        ]),
        Route::new("GET", "/api/credentials/pool", "list_credential_pool").params(&[Param::new(
            "profile",
            Kind::Str,
            false,
        )]),
        Route::new("POST", "/api/credentials/pool", "add_credential_pool_entry")
            .body("CredentialPoolAdd", true)
            .params(&[Param::new("profile", Kind::Str, false)]),
        Route::new(
            "DELETE",
            "/api/credentials/pool/{provider}/{index}",
            "remove_credential_pool_entry",
        )
        .params(&[
            Param::new("provider", Kind::Str, true),
            Param::new("index", Kind::Int, true),
            Param::new("profile", Kind::Str, false),
        ]),
        Route::new("GET", "/api/memory", "get_memory_status").params(&[Param::new(
            "profile",
            Kind::Str,
            false,
        )]),
        Route::new("PUT", "/api/memory/provider", "set_memory_provider")
            .body("MemoryProviderSelect", true)
            .params(&[Param::new("profile", Kind::Str, false)]),
        Route::new("POST", "/api/memory/reset", "reset_memory")
            .body("MemoryReset", true)
            .params(&[Param::new("profile", Kind::Str, false)]),
        Route::new("POST", "/api/ops/doctor", "run_doctor").params(&[Param::new(
            "profile",
            Kind::Str,
            false,
        )]),
        Route::new("POST", "/api/ops/security-audit", "run_security_audit").params(&[Param::new(
            "profile",
            Kind::Str,
            false,
        )]),
        Route::new("POST", "/api/ops/backup", "run_backup")
            .body("BackupRequest", true)
            .params(&[Param::new("profile", Kind::Str, false)]),
        Route::new(
            "GET",
            "/api/ops/backup/download",
            "download_dashboard_backup",
        )
        .params(&[
            Param::new("archive", Kind::Str, true),
            Param::new("profile", Kind::Str, false),
        ]),
        Route::new("POST", "/api/ops/import", "run_import")
            .body("ImportRequest", true)
            .params(&[Param::new("profile", Kind::Str, false)]),
        Route::new("POST", "/api/ops/import-upload", "run_import_upload").params(&[Param::new(
            "profile",
            Kind::Str,
            false,
        )]),
        Route::new("GET", "/api/ops/hooks", "list_hooks").params(&[Param::new(
            "profile",
            Kind::Str,
            false,
        )]),
        Route::new("POST", "/api/ops/hooks", "create_hook")
            .body("HookCreate", true)
            .params(&[Param::new("profile", Kind::Str, false)]),
        Route::new("DELETE", "/api/ops/hooks", "delete_hook")
            .body("HookDelete", true)
            .params(&[Param::new("profile", Kind::Str, false)]),
        Route::new("GET", "/api/ops/checkpoints", "list_checkpoints").params(&[Param::new(
            "profile",
            Kind::Str,
            false,
        )]),
        Route::new("POST", "/api/ops/checkpoints/prune", "prune_checkpoints")
            .params(&[Param::new("profile", Kind::Str, false)]),
    ];
