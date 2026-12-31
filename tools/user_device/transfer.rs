//! Connector transfer validation. The host owns file access, bounded gzip and all transport.
use super::{
    dispatch::{DeviceHost, Dispatch},
    paths::{device_path, native_path},
    routes::{DeviceRequestError as Error, DeviceResult},
};
use serde_json::{json, Value};

pub const TREE_MAX_FILES: usize = 5000;
pub const ANSWER_MAX_BYTES: usize = 900 * 1024;
pub const ANSWER_MAX_DECODED: usize = 64 * 1024 * 1024;
const ANSWER_KEY: &str = "hermes_transfer_gzip";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Operation {
    Scan,
    Upload,
    Pull,
}
impl Operation {
    pub fn timeout_seconds(self) -> u64 {
        if self == Self::Scan {
            900
        } else {
            3600
        }
    }
}
fn sha256(v: &Value) -> bool {
    v.as_str().is_some_and(|s| {
        s.len() == 64
            && s.bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    })
}
fn only(v: &Value, keys: &[&str]) -> bool {
    v.as_object()
        .is_some_and(|m| m.keys().all(|k| keys.contains(&k.as_str())))
}
fn optional_text(v: &Value) -> bool {
    v.is_null() || v.is_string()
}
fn delivered(v: &Value) -> bool {
    only(
        v,
        &[
            "name",
            "path",
            "mimetype",
            "size",
            "sha256",
            "url",
            "expiresAt",
        ],
    ) && v["name"].as_str().is_some_and(|s| !s.is_empty())
        && optional_text(&v["path"])
        && v["mimetype"].is_string()
        && (v["size"].is_null() || v["size"].is_u64())
        && (v["sha256"].is_null() || sha256(&v["sha256"]))
        && v["url"].is_string()
        && optional_text(&v["expiresAt"])
}
fn upload(v: &Value) -> bool {
    only(v, &["path", "sha256", "uploadUrl", "headers"])
        && v["path"].is_string()
        && sha256(&v["sha256"])
        && v["uploadUrl"].is_string()
        && v["headers"]
            .as_object()
            .is_some_and(|m| m.values().all(Value::is_string))
}
fn stage(v: &Value) -> bool {
    only(v, &["path", "size", "sha256", "mimetype"])
        && v["path"].is_string()
        && v["size"].as_u64().is_some_and(|n| n <= 100 * 1024 * 1024)
        && sha256(&v["sha256"])
        && v["mimetype"]
            .as_str()
            .is_some_and(|s| (1..=255).contains(&s.chars().count()))
}
pub fn parse_transfer_request(payload: &Value) -> DeviceResult<Operation> {
    if !payload["path"]
        .as_str()
        .is_some_and(|s| (1..=4096).contains(&s.chars().count()) && !s.contains('\0'))
        || !matches!(payload["mode"].as_str(), Some("file" | "directory"))
    {
        return Err(Error::Invalid);
    }
    match payload["operation"].as_str() {
        Some("scan") if only(payload, &["operation", "path", "mode"]) => Ok(Operation::Scan),
        Some("upload")
            if only(payload, &["operation", "path", "mode", "uploads"])
                && payload["uploads"]
                    .as_array()
                    .is_some_and(|a| a.len() <= TREE_MAX_FILES && a.iter().all(upload)) =>
        {
            Ok(Operation::Upload)
        }
        Some("pull")
            if only(payload, &["operation", "path", "mode", "files"])
                && payload["files"].as_array().is_some_and(|a| {
                    (1..=TREE_MAX_FILES).contains(&a.len()) && a.iter().all(delivered)
                }) =>
        {
            Ok(Operation::Pull)
        }
        _ => Err(Error::Invalid),
    }
}
fn strings(v: &Value) -> bool {
    v.as_array().is_some_and(|a| a.iter().all(Value::is_string))
}
pub fn validated_answer(op: Operation, v: &Value) -> DeviceResult<Value> {
    match op {
        Operation::Scan
            if v["files"]
                .as_array()
                .is_some_and(|a| a.len() <= TREE_MAX_FILES && a.iter().all(stage))
                && v.get("skipped").is_none_or(strings) =>
        {
            Ok(json!({"files":v["files"],"skipped":v.get("skipped").cloned().unwrap_or(json!([]))}))
        }
        Operation::Upload if v["ok"] == true => Ok(json!({"ok":true})),
        Operation::Pull
            if v["pulled_to"].is_string()
                && v["files"].is_u64()
                && v["bytes"].is_u64()
                && v["tree"].is_string()
                && strings(&v["paths"]) =>
        {
            Ok(json!({"pulled_to":v["pulled_to"],
                "files":v["files"],"bytes":v["bytes"],"tree":v["tree"],"paths":v["paths"]}))
        }
        _ => Err(Error::OutcomeUnknown),
    }
}
/// Implement with a trusted local codec. Require one complete gzip member, no trailing bytes.
pub trait TransferCodec {
    fn gzip_base64(&self, data: &[u8]) -> Option<String>;
    fn decode_one(&self, encoded: &str, max_decoded: usize) -> Option<Vec<u8>>;
}
fn envelope(data: &Value, codec: &impl TransferCodec) -> Option<String> {
    let raw = serde_json::to_vec(data).ok()?;
    let encoded = codec.gzip_base64(&raw)?;
    Some(json!({(ANSWER_KEY):encoded}).to_string())
}
pub fn encode_transfer_answer(data: &Value, codec: &impl TransferCodec) -> Option<String> {
    let line = envelope(data, codec)?;
    if line.len() <= ANSWER_MAX_BYTES {
        return Some(line);
    }
    let n = data["files"].as_array().map_or(0, Vec::len);
    envelope(
        &json!({"error":{"code":"TRANSFER_ANSWER_TOO_LARGE","message":
        format!("Compressed answer for {n} entries exceeds 900 KiB. Select a smaller folder.")}}),
        codec,
    )
    .filter(|s| s.len() <= ANSWER_MAX_BYTES)
}
pub fn decode_transfer_answer(output: &str, codec: &impl TransferCodec) -> Option<Value> {
    for line in output
        .lines()
        .rev()
        .filter(|s| s.trim_start().starts_with('{'))
    {
        if line.len() > ANSWER_MAX_BYTES {
            return None;
        }
        let env = serde_json::from_str::<Value>(line).ok()?;
        let Some(encoded) = env[ANSWER_KEY].as_str() else {
            continue;
        };
        let raw = codec.decode_one(encoded, ANSWER_MAX_DECODED)?;
        if raw.len() > ANSWER_MAX_DECODED {
            return None;
        }
        return serde_json::from_slice::<Value>(&raw)
            .ok()
            .filter(Value::is_object);
    }
    None
}
pub fn device_transfers_available(dispatch: &Dispatch<'_>) -> bool {
    dispatch.connected() && dispatch.descriptor["shell_available"] == true
}
/// Transfer handles must be local opaque references. Signed URLs and credentials stay in the host.
fn local_ref(v: &Value) -> bool {
    v.as_str()
        .and_then(|s| s.strip_prefix("local:"))
        .is_some_and(|s| {
            !s.is_empty()
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
        })
}
fn relative(path: &str) -> bool {
    !path.is_empty()
        && !path.contains(['\\', ':'])
        && !path.chars().any(char::is_control)
        && path.split('/').all(|p| !matches!(p, "" | "." | ".."))
}
pub fn device_transfer(
    dispatch: &mut Dispatch<'_>,
    host: &mut impl DeviceHost,
    payload: &Value,
    cwd: Option<&str>,
    approved_paths: &[String],
) -> DeviceResult<Value> {
    let op = parse_transfer_request(payload)?;
    if !device_transfers_available(dispatch) {
        return Err(Error::Disconnected);
    }
    for file in payload["files"].as_array().into_iter().flatten() {
        if !local_ref(&file["url"])
            || !relative(file["name"].as_str().unwrap_or_default())
            || !file["path"].as_str().is_none_or(relative)
        {
            return Err(Error::Unauthorized);
        }
    }
    for upload in payload["uploads"].as_array().into_iter().flatten() {
        if !local_ref(&upload["uploadUrl"])
            || upload["headers"] != json!({})
            || !relative(upload["path"].as_str().unwrap_or_default())
        {
            return Err(Error::Unauthorized);
        }
    }
    let d = dispatch.descriptor;
    let target = device_path(payload["path"].as_str().ok_or(Error::Invalid)?, d, cwd);
    if !target.starts_with('/')
        || target.chars().any(char::is_control)
        || !approved_paths
            .iter()
            .any(|s| !s.trim().is_empty() && device_path(s, d, cwd) == target)
    {
        return Err(Error::Unauthorized);
    }
    let mut request = payload.clone();
    request["path"] = json!(native_path(&target, d["os"] == "windows"));
    request["device"] = json!("user");
    let tool = match op {
        Operation::Scan => "device_scan",
        Operation::Upload => "device_upload",
        Operation::Pull => "device_pull",
    };
    let response = dispatch.authorize_and_dispatch(host, tool, &request)?;
    validated_answer(op, &response)
}
crate::native::inputs::fields! {
    Body {
        error,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn strict_request_and_bounded_answer() {
        let mut v = json!({"operation":"scan","path":"folder","mode":"directory"});
        assert_eq!(parse_transfer_request(&v), Ok(Operation::Scan));
        v["extra"] = json!(true);
        assert_eq!(parse_transfer_request(&v), Err(Error::Invalid));
        assert_eq!(
            validated_answer(Operation::Scan, &json!({"files":[],"secret":"hidden"})),
            Ok(json!({"files":[],"skipped":[]}))
        );
        assert!(!relative("dir/../other"));
    }
}
