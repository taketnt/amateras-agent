//! Reversible storage codec for terminal admission receipts.
use crate::persistence::sqlite::_state::keys::admission_fingerprint;
use serde_json::{json, Value};
pub const RESULT_PREFIX: &str = "gateway.admission.result.v1.";
pub const ADMISSION_PREFIX: &str = "gateway.terminal_admission.v1.";
pub const IDENTITY_PREFIX: &str = "gateway.terminal_identity.v1.";
pub const WORKER_PREFIX: &str = "gateway.terminal_worker.v1.";
pub const STEER_EVIDENCE_PREFIX: &str = "gateway.steer_evidence.v1.";
pub fn steer_evidence_key(id: &str) -> String {
    format!("{STEER_EVIDENCE_PREFIX}{id}")
}
pub fn identity_key(principal: &str, session: &str, request: &str) -> String {
    let fingerprint =
        admission_fingerprint(session, &json!({"principal":principal,"request":request}));
    format!("{IDENTITY_PREFIX}{fingerprint}")
}

pub fn encode_result(mut result: Value) -> Value {
    if let Some(raw) = result.get_mut("_stored") {
        *raw = json!({"v":1,"raw":raw.take()});
        return result;
    }
    let value = &result["result"];
    if let (Some(reply), Some(messages)) = (
        value["final_response"].as_str().filter(|s| !s.is_empty()),
        value["messages"].as_array(),
    ) {
        if let Some(index) = messages.iter().rposition(|row| row["role"] == "assistant") {
            if messages[index]["content"] == reply {
                result["result"]["messages"][index]["content"] = Value::Null;
                result["_stored"] = json!({"v":1,"reply_ref":index});
            }
        }
    }
    result
}
pub fn load_result(text: &str) -> serde_json::Result<Value> {
    let mut result: Value = serde_json::from_str(text)?;
    let Some(meta) = result["_stored"]
        .as_object()
        .filter(|m| m.len() == 2 && m.get("v") == Some(&json!(1)))
    else {
        return Ok(result);
    };
    if let Some(raw) = meta.get("raw") {
        result["_stored"] = raw.clone();
    } else if let Some(index) = meta
        .get("reply_ref")
        .and_then(Value::as_u64)
        .and_then(|n| usize::try_from(n).ok())
    {
        let v = &result["result"];
        let row = &v["messages"][index];
        if v["final_response"].is_string()
            && row["role"] == "assistant"
            && row.get("content") == Some(&Value::Null)
        {
            result["result"]["messages"][index]["content"] = v["final_response"].clone();
            result.as_object_mut().unwrap().remove("_stored");
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn final_reply_reference_is_reversible() {
        let raw = json!({"result":{"final_response":"回答","messages":[{"role":"assistant","content":"回答"},{"role":"assistant","content":"回答"},{"role":"tool","content":"ok"}]}});
        let saved = encode_result(raw.clone());
        assert_eq!(saved["_stored"]["reply_ref"], 1);
        assert_eq!(saved["result"]["messages"][0]["content"], "回答");
        assert!(saved["result"]["messages"][1]["content"].is_null());
        assert_eq!(load_result(&saved.to_string()).unwrap(), raw);
        for envelope in [json!(null), json!({"v":1,"reply_ref":0}), json!({"raw":2})] {
            let input = json!({"_stored":envelope,"result":raw["result"]});
            assert_eq!(
                load_result(&encode_result(input.clone()).to_string()).unwrap(),
                input
            );
        }
    }
    #[test]
    fn only_decodes_exact_references() {
        for reference in [
            json!(-1),
            json!(true),
            json!(0),
            json!(1),
            json!(2),
            json!(3),
            json!(u64::MAX),
        ] {
            let row = json!({"_stored":{"v":1,"reply_ref":reference},"result":{"final_response":"x","messages":[{"role":"user","content":null},{"role":"assistant"},{"role":"assistant","content":"y"}]}});
            assert_eq!(load_result(&row.to_string()).unwrap(), row)
        }
    }
}
