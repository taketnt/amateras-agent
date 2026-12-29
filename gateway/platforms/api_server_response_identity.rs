use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
pub type Counters = BTreeMap<(String, Option<String>, bool), u64>;
pub fn durable_response_id(request_key: &str) -> String {
    let hash = format!("{:x}", Sha256::digest(request_key.as_bytes()));
    format!("resp_{}", &hash[..28])
}
fn ascii_json(value: &Value) -> String {
    use std::fmt::Write;
    let mut text = String::new();
    for ch in value.to_string().chars() {
        if ch < '\u{7f}' {
            text.push(ch)
        } else {
            for unit in ch.encode_utf16(&mut [0; 2]) {
                let _ = write!(text, "\\u{:04x}", *unit);
            }
        }
    }
    text
}
pub fn next_item_id(
    response_id: &str,
    counters: &mut Counters,
    kind: &str,
    call_id: Option<&str>,
    commentary: bool,
) -> Result<String, &'static str> {
    let prefix = match kind {
        "function_call" => "fc",
        "function_call_output" => "fco",
        "reasoning" => "rs",
        "message" => "msg",
        _ => return Err("unsupported output type"),
    };
    let occurrence = counters
        .entry((kind.into(), call_id.map(String::from), commentary))
        .or_default();
    let raw = ascii_json(&json!([
        response_id,
        kind,
        call_id,
        commentary,
        *occurrence
    ]));
    *occurrence = occurrence.checked_add(1).ok_or("output index overflow")?;
    let hash = format!("{:x}", Sha256::digest(raw.as_bytes()));
    Ok(format!("{prefix}_{}", &hash[..24]))
}
pub fn identify_output(items: &[Value], response_id: &str) -> Result<Vec<Value>, &'static str> {
    let mut counts = Counters::new();
    items
        .iter()
        .map(|row| {
            let id = next_item_id(
                response_id,
                &mut counts,
                row["type"].as_str().ok_or("invalid output")?,
                row["call_id"].as_str(),
                row["phase"] == "commentary",
            )?;
            let mut result = row.clone();
            result["id"] = json!(id);
            Ok(result)
        })
        .collect()
}
