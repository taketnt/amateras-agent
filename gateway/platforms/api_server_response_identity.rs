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

#[test]
fn stable_ids_use_ascii_json_and_separate_commentary() {
    assert_eq!(
        durable_response_id("key"),
        "resp_2c70e12b7a0646f92279f427c7b3"
    );
    let items = [
        json!({"type":"message","text":"first"}),
        json!({"type":"message","phase":"commentary"}),
        json!({"type":"message"}),
        json!({"type":"reasoning"}),
        json!({"type":"function_call","call_id":"雪🚀"}),
        json!({"type":"function_call_output","call_id":"雪🚀"}),
    ];
    let output = identify_output(&items, "r").unwrap();
    assert_eq!(output, identify_output(&items, "r").unwrap());
    assert_eq!(output[0]["text"], "first");
    assert!(items[0].get("id").is_none());
    assert_eq!(
        output
            .iter()
            .map(|v| v["id"].as_str().unwrap())
            .collect::<Vec<_>>(),
        [
            "msg_2ed8b415567f8883ce6726ba",
            "msg_ac19728fbb2f20400895bafb",
            "msg_f38a147f0421d4ae3d2c8a26",
            "rs_c19b551b878934a604807408",
            "fc_e015a9cd1cc2ed8ed7a55173",
            "fco_47b2eb15b1c1e6ad94cb7ab7"
        ]
    );
    assert!(identify_output(&[json!({"type":"unknown"})], "r").is_err());
}
