use serde_json::Value;
pub const MAX_TODO_RESULT_CHARS: usize = 512_000;
pub const DB_ROW_SNAPSHOT: &str = "_db_row_snapshot";
pub const CANONICAL_ROW: &str = "_canonical_row";
pub const TOOL_CALL_UID: &str = "_tool_call_uid";
pub const DATA_USE: &str = "data_use";
pub const ABSORBED_ROW_IDS: &str = "_absorbed_row_ids";
pub const RESTORED_FROM_STORE: &str = "_restored_from_store";
pub const TOOL_WRITE_RETRY: &str = "_tool_write_retry";
pub const PERSIST_AFTER_ADMISSION_INTERRUPT: &str = "_persist_after_admission_interrupt";
pub fn lift_data_use(row: &mut Value) {
    if let Some(use_list) = row["display_metadata"][DATA_USE]
        .as_array()
        .filter(|a| !a.is_empty())
    {
        row[DATA_USE] = Value::Array(use_list.clone());
    }
}
pub fn coerce_epoch(value: &Value) -> Option<f64> {
    value
        .as_f64()
        .or_else(|| value.as_str()?.trim().parse().ok())
        .filter(|ts| (0.0..=4_200_000_000.0).contains(ts))
}
pub fn is_image_part(part: &Value) -> bool {
    matches!(
        part["type"].as_str(),
        Some("image" | "image_url" | "input_image")
    )
}
pub use crate::session_rules::timestamps::strip_leading_timestamp_prefixes;

crate::native::inputs::fields! {
    Message {
        display_metadata,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Part {
        type_field ["type"],
    }
}

pub const EPOCH_MAX: f64 = 4_200_000_000.0;
