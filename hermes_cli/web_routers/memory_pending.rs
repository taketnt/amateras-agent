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
