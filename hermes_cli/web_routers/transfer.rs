use crate::hermes_cli::web_server::{Kind, Param, Route};
pub const ROUTER: &[Route] = &[
    Route::new(
        "GET",
        "/api/ops/backup/chunk",
        "read_dashboard_backup_chunk",
    )
    .router("transfer")
    .params(&[
        Param::new("archive", Kind::Str, true),
        Param::new("offset", Kind::Int, false)
            .fallback("0")
            .range(0, i64::MAX),
        Param::new("length", Kind::Int, false)
            .fallback("8388608")
            .range(1, 8 * 1024 * 1024),
        Param::new("profile", Kind::Str, false),
    ]),
    Route::new("POST", "/api/ops/transfer/chunk", "append_transfer_chunk")
        .router("transfer")
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("POST", "/api/ops/transfer/restore", "restore_transfer")
        .router("transfer")
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("POST", "/api/ops/transfer/pack", "pack_transfer_profiles")
        .router("transfer")
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new(
        "POST",
        "/api/ops/transfer/pack/discard",
        "discard_transfer_pack",
    )
    .router("transfer")
    .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("GET", "/api/ops/transfer/profiles", "list_receivable_names")
        .router("transfer")
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new(
        "POST",
        "/api/ops/transfer/profiles",
        "receive_transfer_profiles",
    )
    .router("transfer")
    .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new(
        "GET",
        "/api/ops/transfer/profiles/status",
        "transfer_profiles_status",
    )
    .router("transfer")
    .params(&[
        Param::new("action_id", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
    ]),
    Route::new(
        "POST",
        "/api/ops/transfer/profiles/undo",
        "undo_transfer_profiles",
    )
    .router("transfer")
    .params(&[Param::new("profile", Kind::Str, false)]),
];

crate::native::inputs::fields! {
    Body {
        action_id || "",
        archive || "",
        data || "",
        offset,
        profiles,
        size,
        upload_id || "",
    }
}

pub const CHUNK_MAX: usize = 8 * 1024 * 1024;
pub const UPLOAD_STALE_SECONDS: usize = 3600;

crate::native::inputs::fields! {
    @module option_inputs;
    Body {
        request_key,
    }
    Item {
        archive_root,
        name,
    }
    Result {
        created || [],
        undone || [],
    }
}
