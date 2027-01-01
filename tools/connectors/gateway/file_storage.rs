use super::{
    errors::{GatewayResult, ToolGatewayError as Error},
    file_paths::check_tree_paths_with,
    wire::{normalize, TREE_MAX_BYTES, TREE_MAX_FILES},
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

fn denied() -> Error {
    Error::refuse(
        "FILE_NOT_ALLOWED",
        "Only local storage handles are accepted.",
    )
}
fn mismatch() -> Error {
    Error::new("FILE_CHECKSUM_MISMATCH", "Staging manifest does not match.")
        .mark_after_gateway_answer()
}
pub fn require_storage(handle: &str) -> GatewayResult<()> {
    if !handle.strip_prefix("local:").is_some_and(|h| {
        !h.is_empty()
            && h.len() <= 512
            && h.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
    }) {
        return Err(denied());
    }
    Ok(())
}
/// The host owns profile-local handles. All access needs an explicit permit bound
/// to scope, connector, arguments, device and path. No network or credential export.
pub trait FileHost {
    fn scope(&self) -> &str;
    fn is_nfc(&self, path: &str) -> bool {
        path.is_ascii()
    }
    fn approve_files(&mut self, scope: &str, request: &Value) -> bool;
    /// Check path policy, symlinks, secret filters, limits and file identity at open.
    fn scan(&mut self, scope: &str, device: &str, path: &str, mode: &str) -> GatewayResult<Value>;
    fn stage(&mut self, scope: &str, request: &Value) -> GatewayResult<Value>;
    /// Recheck hashes against the approved snapshot before publishing locally.
    fn upload(
        &mut self,
        scope: &str,
        device: &str,
        path: &str,
        mode: &str,
        uploads: &[Value],
    ) -> GatewayResult<()>;
    /// Check writable workspace, no-follow, capacity, destination and no clobber.
    fn preflight(
        &mut self,
        scope: &str,
        device: &str,
        target: Option<&str>,
        mode: &str,
        names: &[String],
        bytes: u64,
    ) -> GatewayResult<()>;
    fn read_local(&mut self, scope: &str, handle: &str, limit: u64) -> GatewayResult<Vec<u8>>;
    /// Stage privately and publish atomically with no overwrite. Recheck live consent.
    fn publish(
        &mut self,
        scope: &str,
        device: &str,
        target: Option<&str>,
        mode: &str,
        files: &[(String, Vec<u8>)],
    ) -> GatewayResult<String>;
}
pub fn check_scope(host: &dyn FileHost, scope: &str) -> GatewayResult<()> {
    if scope.trim().is_empty() || host.scope() != scope {
        Err(denied())
    } else {
        Ok(())
    }
}
pub fn entries(result: &Value, host: &dyn FileHost) -> GatewayResult<Vec<Value>> {
    let raw = result["files"].as_array().ok_or_else(denied)?;
    if raw.is_empty() {
        return Err(Error::refuse("FILE_EMPTY", "No files selected."));
    }
    if raw.len() > TREE_MAX_FILES {
        return Err(Error::refuse("TREE_TOO_LARGE", "Too many files."));
    }
    let mut files = vec![];
    let mut paths = vec![];
    let mut total = 0;
    for row in raw {
        let file = normalize("StageEntry", row, true).map_err(|_| denied())?;
        total += file["size"].as_u64().ok_or_else(denied)?;
        if total > TREE_MAX_BYTES {
            return Err(Error::refuse("TREE_TOO_LARGE", "Directory too large."));
        }
        paths.push(file["path"].as_str().ok_or_else(denied)?.to_owned());
        files.push(file);
    }
    check_tree_paths_with(&paths, |s| host.is_nfc(s))?;
    Ok(files)
}
pub fn manifest_digest(files: &[Value]) -> String {
    let mut ordered: Vec<_> = files.iter().collect();
    ordered.sort_by(|a, b| a["path"].as_str().cmp(&b["path"].as_str()));
    let mut hash = Sha256::new();
    hash.update(b"[");
    for (i, f) in ordered.iter().enumerate() {
        if i > 0 {
            hash.update(b",");
        }
        hash.update(format!(
            r#"{{"path":{},"size":{},"sha256":{},"mimetype":{}}}"#,
            f["path"], f["size"], f["sha256"], f["mimetype"]
        ));
    }
    hash.update(b"]");
    format!("{:x}", hash.finalize())
}
pub fn stage(
    host: &mut dyn FileHost,
    scope: &str,
    request: &Value,
    device: &str,
    path: &str,
) -> GatewayResult<Value> {
    check_scope(host, scope)?;
    let req = normalize("ConnectorFileStageRequest", request, true).map_err(|_| denied())?;
    let files = entries(&req, host)?;
    let mode = req["mode"].as_str().ok_or_else(denied)?;
    if mode == "file" && files.len() != 1
        || req["totalBytes"].as_u64()
            != Some(files.iter().filter_map(|v| v["size"].as_u64()).sum::<u64>())
    {
        return Err(denied());
    }
    let digest = manifest_digest(&files);
    let approved = json!({"action":"stage","device":device,"path":path,"request":req});
    if !host.approve_files(scope, &approved) {
        return Err(denied());
    }
    check_scope(host, scope)?;
    let raw = host.stage(scope, &req)?;
    let response = normalize("ConnectorFileStageResponse", &raw, true).map_err(|_| mismatch())?;
    if response["manifestSha256"] != digest {
        return Err(mismatch());
    }
    let descriptor = &response["descriptor"];
    if descriptor["kind"] == "staged_tree"
        && (descriptor["stageId"] != response["stageId"] || descriptor["manifestSha256"] != digest)
    {
        return Err(mismatch());
    }
    let by_path: BTreeMap<_, _> = files
        .iter()
        .map(|v| (v["path"].as_str().unwrap_or(""), v))
        .collect();
    let expected: BTreeSet<_> = files.iter().filter_map(|v| v["sha256"].as_str()).collect();
    let mut actual: BTreeSet<_> = response["present"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let uploads = response["uploads"].as_array().ok_or_else(mismatch)?;
    let mut seen = BTreeSet::new();
    for u in uploads {
        let p = u["path"].as_str().ok_or_else(mismatch)?;
        let item = by_path.get(p).ok_or_else(mismatch)?;
        if !seen.insert(p) || item["sha256"] != u["sha256"] {
            return Err(mismatch());
        }
        require_storage(u["uploadUrl"].as_str().unwrap_or(""))
            .map_err(Error::mark_after_gateway_answer)?;
        if u["headers"] != json!({}) {
            return Err(denied().mark_after_gateway_answer());
        }
        actual.insert(u["sha256"].as_str().ok_or_else(mismatch)?);
    }
    if expected != actual {
        return Err(mismatch());
    }
    check_scope(host, scope).map_err(Error::mark_after_gateway_answer)?;
    if !uploads.is_empty() {
        host.upload(scope, device, path, mode, uploads)
            .map_err(Error::mark_after_gateway_answer)?;
    }
    Ok(descriptor.clone())
}
crate::native::patterns::compiled!(
    HOST_LABEL_PATTERN,
    r#"\A(?:[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?)\z"#
);

crate::native::inputs::required! {
    Old {
        descriptor,
        expires_at,
        upload_url,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn local_only_and_manifest_order() {
        assert!(require_storage("https://example.org").is_err());
        assert!(require_storage("local:../a").is_err());
        assert!(require_storage("local:file-1").is_ok());
        let a = json!({"path":"a","size":0,"mimetype":"m","sha256":"x"});
        let b = json!({"path":"b","size":1,"mimetype":"n","sha256":"y"});
        assert_eq!(
            manifest_digest(&[b.clone(), a.clone()]),
            manifest_digest(&[a, b])
        );
    }
}
