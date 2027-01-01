use crate::hermes_cli::web_server::{Kind, Param, Route};
pub const ROUTER: &[Route] = &[
    Route::new("GET", "/api/memory/pending", "list_pending_memory")
        .router("memory_pending")
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new(
        "POST",
        "/api/memory/pending/{pending_id}/approve",
        "approve_pending_memory",
    )
    .router("memory_pending")
    .body("PendingMemoryActionBody", false)
    .params(&[
        Param::new("pending_id", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
    ]),
    Route::new(
        "POST",
        "/api/memory/pending/{pending_id}/discard",
        "discard_pending_memory",
    )
    .router("memory_pending")
    .body("PendingMemoryActionBody", false)
    .params(&[
        Param::new("pending_id", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
    ]),
];

crate::native::inputs::fields! {
    Payload {
        action,
        operations,
        summary,
        target,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Rec {
        action,
        created_at => 0.0,
        id,
        origin,
        payload,
        summary,
        target,
    }
}

crate::native::inputs::required! {
    Rec {
        id,
    }
    Result {
        cron_warning,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Result {
        cron_warning,
    }
}

crate::native::inputs::checks! {
    Result {
        has_cron_warning ["cron_warning"] truthy,
    }
}
