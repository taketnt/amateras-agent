//! Only unsupported requests fall back to pushing. Timeouts consume the budget.
use super::protocol::{LSPProtocolError, LSPRequestError};
use serde_json::{json, Value};
use std::time::Duration;
#[derive(Debug)]
pub enum RequestError {
    Timeout,
    Rejected(LSPRequestError),
    Protocol(LSPProtocolError),
}
pub trait Client {
    fn server_id(&self) -> &str;
    fn sync_unsupported(&self) -> bool;
    fn mark_sync_unsupported(&mut self);
    fn send_request_with_retry(
        &mut self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, RequestError>;
}
pub fn supported<C: Client + ?Sized>(client: &C) -> bool {
    client.server_id() == "typescript" && !client.sync_unsupported()
}
pub fn request<C: Client + ?Sized>(
    client: &mut C,
    path: &str,
    timeout: Duration,
) -> Result<Option<Vec<Value>>, RequestError> {
    if !supported(client) || timeout.is_zero() {
        return Ok(None);
    }
    let mut out = Vec::new();
    for command in ["syntacticDiagnosticsSync", "semanticDiagnosticsSync"] {
        let params = json!({"command":"typescript.tsserverRequest",
            "arguments":[command,{"file":path,"includeLinePosition":true},{"executionTarget":0}]});
        let reply =
            match client.send_request_with_retry("workspace/executeCommand", params, timeout) {
                Ok(value) => value,
                Err(RequestError::Timeout) => return Err(RequestError::Timeout),
                Err(RequestError::Protocol(_)) => return Ok(None),
                Err(RequestError::Rejected(_)) => {
                    client.mark_sync_unsupported();
                    return Ok(None);
                }
            };
        let Some(body) = reply["body"].as_array().filter(|_| {
            reply
                .get("success")
                .is_none_or(|v| v.as_bool() == Some(true))
        }) else {
            client.mark_sync_unsupported();
            return Ok(None);
        };
        out.extend(body.iter().filter_map(from_tsserver));
    }
    Ok(Some(out))
}
pub fn from_tsserver(item: &Value) -> Option<Value> {
    let loc = |v: &Value| {
        if !v.is_object() {
            return None;
        }
        let number = |key: &str| v[key].as_i64().unwrap_or(1).saturating_sub(1);
        Some(json!({"line":number("line"),"character":number("offset")}))
    };
    let severity = match item["category"].as_str() {
        Some("warning") => 2,
        Some("message") => 3,
        Some("suggestion") => 4,
        _ => 1,
    };
    let source = item["source"]
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or("typescript");
    let mut diag = json!({"range":{"start":loc(&item["startLocation"])?,"end":loc(&item["endLocation"])?},
        "severity":severity,"source":source,"message":item["message"].as_str().unwrap_or_default()});
    if !item["code"].is_null() {
        diag["code"] = item["code"].clone();
    }
    Some(diag)
}

crate::native::inputs::fields! {
    @module result_inputs;
    Item {
        category || "error",
        code,
        end_location ["endLocation"],
        message || "",
        source || "typescript",
        start_location ["startLocation"],
    }
    Reply {
        body,
        success => true,
    }
}

crate::native::inputs::required! {
    Item {
        code,
    }
}

crate::native::inputs::assign! {
    Diag {
        set_code ["code"],
    }
}

crate::native::inputs::checks! {
    Item {
        code_is_not_null ["code"] ne => null,
    }
}
