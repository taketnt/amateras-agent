use serde_json::Value;
pub fn strip_session_list_rows(rows: &mut [Value]) {
    for row in rows.iter_mut().filter_map(Value::as_object_mut) {
        row.remove("system_prompt");
        row.remove("model_config");
    }
}
