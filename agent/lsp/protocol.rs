//! Bounded framing over a buffered LSP byte stream.
use serde_json::{json, Value};
use std::{
    fmt,
    io::{BufRead, Read},
};
pub const ERROR_CONTENT_MODIFIED: i64 = -32801;
pub const ERROR_METHOD_NOT_FOUND: i64 = -32601;
pub const MAX_HEADER_BYTES: usize = 8192;
pub const MAX_BODY_BYTES: usize = 64 * 1024 * 1024;
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LSPProtocolError(pub String);
impl fmt::Display for LSPProtocolError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for LSPProtocolError {}
impl From<std::io::Error> for LSPProtocolError {
    fn from(e: std::io::Error) -> Self {
        Self(e.to_string())
    }
}
#[derive(Clone, Debug, PartialEq)]
pub struct LSPRequestError {
    pub code: i64,
    pub message: String,
    pub data: Value,
}
impl fmt::Display for LSPRequestError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "LSP error {}: {}", self.code, self.message)
    }
}
impl std::error::Error for LSPRequestError {}
pub fn encode_message(obj: &Value) -> Vec<u8> {
    let body = obj.to_string();
    let mut out = format!("Content-Length: {}\r\n\r\n", body.len()).into_bytes();
    out.extend_from_slice(body.as_bytes());
    out
}
pub fn read_message(reader: &mut impl BufRead) -> Result<Option<Value>, LSPProtocolError> {
    let mut length = None;
    let mut total = 0;
    let mut buf = Vec::new();
    loop {
        buf.clear();
        let n = (&mut *reader)
            .take((MAX_HEADER_BYTES + 1 - total) as u64)
            .read_until(b'\n', &mut buf)?;
        if total == 0 && n == 0 {
            return Ok(None);
        }
        total += n;
        if total > MAX_HEADER_BYTES {
            return Err(LSPProtocolError(
                "LSP header block exceeded 8 KiB without terminator".into(),
            ));
        }
        if !buf.ends_with(b"\r\n") {
            return Err(LSPProtocolError(
                "unexpected EOF or malformed line ending in LSP headers".into(),
            ));
        }
        if n == 2 {
            break;
        }
        if !buf.is_ascii() {
            return Err(LSPProtocolError("non-ASCII LSP header".into()));
        }
        let line = std::str::from_utf8(&buf[..n - 2]).expect("ASCII header");
        let Some((key, value)) = line.split_once(':').filter(|(k, _)| !k.trim().is_empty()) else {
            return Err(LSPProtocolError("malformed LSP header line".into()));
        };
        if key.trim().eq_ignore_ascii_case("content-length") {
            if length.is_some() {
                return Err(LSPProtocolError("duplicate Content-Length".into()));
            }
            let size = value
                .trim()
                .parse::<usize>()
                .map_err(|_| LSPProtocolError("non-integer Content-Length".into()))?;
            if size > MAX_BODY_BYTES {
                return Err(LSPProtocolError(format!(
                    "unreasonable Content-Length: {size}"
                )));
            }
            length = Some(size);
        }
    }
    let size =
        length.ok_or_else(|| LSPProtocolError("LSP message missing Content-Length".into()))?;
    let mut body = Vec::new();
    (&mut *reader).take(size as u64).read_to_end(&mut body)?;
    if body.len() != size {
        return Err(LSPProtocolError(format!(
            "truncated LSP body: expected {size} bytes, got {}",
            body.len()
        )));
    }
    let text = std::str::from_utf8(&body)
        .map_err(|e| LSPProtocolError(format!("non-UTF-8 LSP body: {e}")))?;
    serde_json::from_str(text)
        .map(Some)
        .map_err(|e| LSPProtocolError(format!("invalid JSON in LSP body: {e}")))
}
pub fn make_notification(method: &str, params: Value) -> Value {
    let mut msg = json!({"jsonrpc":"2.0","method":method});
    if !params.is_null() {
        msg["params"] = params;
    }
    msg
}
pub fn make_request(id: impl Into<Value>, method: &str, params: Value) -> Value {
    let mut msg = make_notification(method, params);
    msg["id"] = id.into();
    msg
}
pub fn make_response(id: Value, result: Value) -> Value {
    json!({"jsonrpc":"2.0","id":id,"result":result})
}
pub fn make_error_response(id: Value, code: i64, message: &str, data: Value) -> Value {
    let mut err = json!({"code":code,"message":message});
    if !data.is_null() {
        err["data"] = data;
    }
    json!({"jsonrpc":"2.0","id":id,"error":err})
}
pub fn classify_message(msg: &Value) -> (&'static str, Value) {
    if msg["jsonrpc"] == "2.0" {
        match (msg.get("id"), msg.get("method")) {
            (Some(id), Some(_)) => return ("request", id.clone()),
            (Some(id), None) if msg.get("result").is_some() || msg.get("error").is_some() => {
                return ("response", id.clone())
            }
            (None, Some(m)) => return ("notification", m.clone()),
            _ => {}
        }
    }
    ("invalid", Value::Null)
}

crate::native::failure::named! {
    @ LSPProtocolError: ["Exception"],
}

crate::native::inputs::fields! {
    Msg {
        jsonrpc,
    }
}

crate::native::inputs::required! {
    Msg {
        id,
        method,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Msg {
        error ["error"],
        id ["id"],
        method ["method"],
        result ["result"],
    }
}

crate::native::inputs::checks! {
    Msg {
        jsonrpc_is_not_2_0 ["jsonrpc"] ne => "2.0",
    }
}
