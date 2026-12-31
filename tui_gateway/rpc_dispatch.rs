//! Decode a single JSON-RPC 2.0 message. Invalid parameters never reach the host.
use super::contracts::registry::{v1, Contract};
use serde_json::{json, Value};
pub fn error(id: &Value, code: i32, reason: &str) -> Value {
    json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":reason,"data":{"reason":reason}}})
}
pub fn parse(text: &str) -> Result<Value, Value> {
    if text.len() > super::transport::MAX_FRAME {
        return Err(error(&Value::Null, -32600, "frame_too_large"));
    }
    serde_json::from_str(text).map_err(|_| error(&Value::Null, -32700, "parse_error"))
}
pub fn validate(request: &Value) -> Result<&'static Contract, Value> {
    let id = &request["id"];
    if request["jsonrpc"] != "2.0"
        || !(id.is_i64() || id.is_u64() || id.is_string())
        || request.get("result").is_some()
        || request.get("error").is_some()
        || !request["method"].is_string()
    {
        return Err(error(&Value::Null, -32600, "invalid_request"));
    }
    let name = request["method"].as_str().unwrap_or_default();
    let spec = v1(name).ok_or_else(|| error(id, -32601, "unknown_method"))?;
    let empty = json!({});
    let p = request.get("params").unwrap_or(&empty);
    if !p.is_object() || spec.check_input(p).is_err() {
        return Err(error(id, 4001, "invalid_params"));
    }
    Ok(spec)
}
pub fn checked(spec: &Contract, id: &Value, result: Value) -> Value {
    if spec.check_output(&result).is_err() {
        return error(id, -32603, "invalid_result");
    }
    json!({"jsonrpc":"2.0","id":id,"result":result})
}
