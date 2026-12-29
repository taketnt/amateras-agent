//! Device execution stays behind the session owner, scoped approval and one-use host permit.
use super::errors::{GatewayResult, ToolGatewayError};
use crate::tools::user_device::{
    dispatch::{DeviceHost, Dispatch},
    transfer::{device_transfer, encode_transfer_answer, TransferCodec, ANSWER_MAX_DECODED},
};
use serde_json::{json, Value};

pub fn transfer(
    dispatch: &mut Dispatch<'_>,
    host: &mut impl DeviceHost,
    payload: &Value,
    approved_paths: &[String],
) -> GatewayResult<Value> {
    let path = payload["path"].as_str().unwrap_or_default();
    let absolute = path.starts_with('/') && !path.starts_with("//")
        || dispatch.descriptor["os"] == "windows"
            && path.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
            && (path.get(1..3) == Some(":/") || path.get(1..3) == Some(":\\"));
    if !absolute {
        return Err(ToolGatewayError::refuse(
            "FILE_NOT_ALLOWED",
            "Expected an absolute device path.",
        ));
    }
    device_transfer(dispatch, host, payload, None, approved_paths).map_err(|_| {
        ToolGatewayError::new(
            "OUTCOME_UNKNOWN",
            "Device transfer unavailable or not confirmed. Do not retry automatically.",
        )
    })
}
pub fn transfer_answer(
    dispatch: &mut Dispatch<'_>,
    host: &mut impl DeviceHost,
    input: &[u8],
    approved_paths: &[String],
    codec: &impl TransferCodec,
) -> Option<String> {
    let result = match (input.len() <= ANSWER_MAX_DECODED)
        .then(|| serde_json::from_slice::<Value>(input).ok())
        .flatten()
    {
        Some(payload) => transfer(dispatch, host, &payload, approved_paths)
            .unwrap_or_else(|e| json!({"error":{"code":e.code,"message":e.message}})),
        None => {
            json!({"error":{"code":"FILE_NOT_ALLOWED","message":"Invalid transfer or inaccessible path."}})
        }
    };
    encode_transfer_answer(&result, codec)
}
