//! Public summary never includes the free-form preview. No upload or disk access.
use super::debug_summary::{config_shape, log_counts};
use serde_json::{json, Value};
pub fn summary(log: &str, config: &Value, defaults: &Value) -> Value {
    json!({"logs":log_counts(log,&["agent","gateway","tools","api"]),"config":config_shape(config,defaults)})
}

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    pub struct LogSnapshot {
        path: Option<std::path::PathBuf>,
        tail_text: String,
        full_text: Option<String>,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    pub struct DebugShareResult {
        urls: serde_json::Map<String, serde_json::Value>,
        failures: Vec<serde_json::Value>,
        redacted: bool,
        auto_delete_seconds: i64,
        report: String => "",
    }
}

pub const ORDERED_FULL_LOGS: &[&str] = &["agent", "gateway", "gui", "desktop", "update", "handoff"];

pub const ORDERED_REPORT_LOGS: &[&str] = &[
    "agent", "errors", "gateway", "gui", "desktop", "update", "handoff",
];

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        expire_at => 0,
        url => "",
    }
    Res {
        id,
    }
}

pub const MAX_LOG_BYTES: usize = 512_000;
pub const AUTO_DELETE_SECONDS: usize = 21600;

crate::native::inputs::required! {
    Bundle {
        report,
    }
    St {
        escalated,
        heal_events,
        messages_healed,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Words {
        local ["local"],
        upload ["upload"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Res {
        expiresat_or_expires_at ["expiresAt", "expires_at"],
        viewurl_or_view_url ["viewUrl", "view_url"],
    }
}
