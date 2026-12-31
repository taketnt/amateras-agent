use crate::hermes_cli::web_server::{Kind, Param, Route};
pub const ROUTER: &[Route] =
    &[
        Route::new(
            "GET",
            "/api/ops/backup/chunk",
            "read_dashboard_backup_chunk",
        )
        .params(&[
            Param::new("archive", Kind::Str, true),
            Param::new("offset", Kind::Int, false),
            Param::new("length", Kind::Int, false),
            Param::new("profile", Kind::Str, false),
        ]),
        Route::new("POST", "/api/ops/transfer/chunk", "append_transfer_chunk")
            .params(&[Param::new("profile", Kind::Str, false)]),
        Route::new("POST", "/api/ops/transfer/restore", "restore_transfer").params(&[Param::new(
            "profile",
            Kind::Str,
            false,
        )]),
        Route::new("POST", "/api/ops/transfer/pack", "pack_transfer_profiles")
            .params(&[Param::new("profile", Kind::Str, false)]),
        Route::new(
            "POST",
            "/api/ops/transfer/pack/discard",
            "discard_transfer_pack",
        )
        .params(&[Param::new("profile", Kind::Str, false)]),
        Route::new("GET", "/api/ops/transfer/profiles", "list_receivable_names")
            .params(&[Param::new("profile", Kind::Str, false)]),
        Route::new(
            "POST",
            "/api/ops/transfer/profiles",
            "receive_transfer_profiles",
        )
        .params(&[Param::new("profile", Kind::Str, false)]),
        Route::new(
            "GET",
            "/api/ops/transfer/profiles/status",
            "transfer_profiles_status",
        )
        .params(&[
            Param::new("action_id", Kind::Str, true),
            Param::new("profile", Kind::Str, false),
        ]),
        Route::new(
            "POST",
            "/api/ops/transfer/profiles/undo",
            "undo_transfer_profiles",
        )
        .params(&[Param::new("profile", Kind::Str, false)]),
    ];
