//! Native media capture, restoration and idempotent admission matching.
use super::session_contract::{AuthorityRefusal, SessionResult};
use crate::persistence::{
    authority::admissions::{AdmissionRepository, AdmissionStatus, ResultRow},
    core::canonical::canonical_dumps,
};
pub use crate::session_rules::media::{admission_media_references, hosted_document_references};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};
pub const ATTACHMENT_LIMIT: usize = 10;
fn invalid() -> AuthorityRefusal {
    AuthorityRefusal::new("invalid_params")
}
fn storage() -> AuthorityRefusal {
    AuthorityRefusal::new("storage_unavailable")
}
fn conflict() -> AuthorityRefusal {
    AuthorityRefusal::new("admission_conflict")
}
pub fn native_inputs_store(document_cache: &Path) -> PathBuf {
    document_cache.join("native-inputs")
}
pub fn sniff_image_mime(data: &[u8]) -> Option<&'static str> {
    if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if data.starts_with(b"\xff\xd8\xff") {
        Some("image/jpeg")
    } else if data.starts_with(b"GIF87a") || data.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if data.starts_with(b"RIFF") && data.get(8..12) == Some(&b"WEBP"[..]) {
        Some("image/webp")
    } else {
        None
    }
}
fn hash_file(file: &mut fs::File, hash: &mut Sha256) -> std::io::Result<u64> {
    let mut total = 0u64;
    let mut block = [0u8; 8192];
    loop {
        let n = file.read(&mut block)?;
        if n == 0 {
            return Ok(total);
        }
        hash.update(&block[..n]);
        total += n as u64;
    }
}
fn check_regular(path: &Path) -> SessionResult<fs::File> {
    if !path.is_absolute() || path.canonicalize().map_err(|_| storage())? != path {
        return Err(invalid());
    }
    let meta = path.symlink_metadata().map_err(|_| storage())?;
    if !meta.is_file() {
        return Err(invalid());
    }
    let f = fs::File::open(path).map_err(|_| storage())?;
    let opened = f.metadata().map_err(|_| storage())?;
    if !opened.is_file() {
        return Err(invalid());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.dev() != opened.dev() || meta.ino() != opened.ino() || opened.nlink() != 1 {
            return Err(invalid());
        }
    }
    Ok(f)
}
pub(crate) fn private_dir(dir: &Path) -> SessionResult<PathBuf> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(dir).map_err(|_| storage())?;
    let root = dir.canonicalize().map_err(|_| storage())?;
    if dir != root {
        return Err(invalid());
    }
    Ok(root)
}
pub(crate) fn publish(target: &Path, data: &[u8]) -> SessionResult<()> {
    static SERIAL: AtomicU64 = AtomicU64::new(0);
    let tmp = target.with_file_name(format!(
        ".capture-{}-{}",
        std::process::id(),
        SERIAL.fetch_add(1, Ordering::Relaxed)
    ));
    let mut options = OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&tmp).map_err(|_| storage())?;
    let result = (|| -> std::io::Result<()> {
        file.write_all(data)?;
        file.sync_all()?;
        drop(file);
        match fs::hard_link(&tmp, target) {
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(()),
            r => r,
        }
    })();
    let _ = fs::remove_file(&tmp);
    result.map_err(|_| storage())?;
    let mut existing = check_regular(target)?;
    if existing.metadata().map_err(|_| storage())?.len() != data.len() as u64 {
        return Err(conflict());
    }
    let mut actual = Sha256::new();
    hash_file(&mut existing, &mut actual).map_err(|_| storage())?;
    if actual.finalize() != Sha256::digest(data) {
        return Err(conflict());
    }
    Ok(())
}
pub(crate) fn read_staged(path: &Path, dir: &Path, limit: u64) -> SessionResult<Vec<u8>> {
    if path.parent() != Some(dir) {
        return Err(invalid());
    }
    let file = check_regular(path)?;
    let mut data = Vec::new();
    file.take(limit.saturating_add(1))
        .read_to_end(&mut data)
        .map_err(|_| storage())?;
    if data.is_empty() || data.len() as u64 > limit {
        return Err(invalid());
    }
    Ok(data)
}
pub fn capture_native_media(
    root: &Path,
    staging: &Path,
    paths: &[PathBuf],
    max_bytes: u64,
) -> SessionResult<Vec<Value>> {
    if paths.is_empty() {
        return Ok(vec![]);
    }
    let root = private_dir(root)?;
    let mut remaining = if max_bytes == 0 { u64::MAX } else { max_bytes };
    let mut out = vec![];
    for path in paths {
        let bytes = read_staged(path, staging, remaining)?;
        remaining -= bytes.len() as u64;
        let hash = format!("{:x}", Sha256::digest(&bytes));
        let target = private_dir(&root.join(&hash))?.join(path.file_name().ok_or_else(invalid)?);
        publish(&target, &bytes)?;
        out.push(json!({"path":target,"sha256":hash,"size":bytes.len()}))
    }
    Ok(out)
}
pub fn restore_native_media(root: &Path, references: &[Value]) -> SessionResult<Vec<Value>> {
    let mut out = Vec::new();
    for r in references {
        let path = Path::new(r["path"].as_str().ok_or_else(storage)?);
        let digest = r["sha256"].as_str().ok_or_else(storage)?;
        if r.as_object().is_none_or(|m| m.len() != 3)
            || digest.len() != 64
            || !digest.bytes().all(|b| b.is_ascii_hexdigit())
            || path.parent() != Some(root.join(digest).as_path())
        {
            return Err(storage());
        }
        let mut file = check_regular(path).map_err(|_| storage())?;
        let mut h = Sha256::new();
        let len = hash_file(&mut file, &mut h).map_err(|_| storage())?;
        if Some(len) != r["size"].as_u64() || format!("{:x}", h.finalize()) != digest {
            return Err(storage());
        }
        out.push(json!(path))
    }
    Ok(out)
}
pub fn admit_attachments(
    root: &Path,
    staging: &Path,
    input: &Value,
    limit: u64,
    prior: Option<(&Value, bool)>,
) -> SessionResult<Value> {
    if input.is_null() {
        return Ok(json!({}));
    }
    let items = input
        .as_array()
        .filter(|a| !a.is_empty() && a.len() <= ATTACHMENT_LIMIT)
        .ok_or_else(invalid)?;
    let mut paths = vec![];
    let mut types = vec![];
    for item in items {
        let path = PathBuf::from(item["path"].as_str().ok_or_else(invalid)?);
        let mime = item["mime"].as_str().ok_or_else(invalid)?;
        if item.as_object().is_none_or(|m| m.len() != 2)
            || !path.is_absolute()
            || path.parent() != Some(staging)
            || !(matches!(
                mime,
                "image/png" | "image/jpeg" | "image/gif" | "image/webp"
            ) || mime.starts_with("audio/")
                || mime.starts_with("video/"))
        {
            return Err(invalid());
        }
        paths.push(path);
        types.push(mime)
    }
    if let Some((old, terminal)) = prior {
        if let Some(committed) = old.get("attachments_v1") {
            let refs = committed["media"].as_array().ok_or_else(storage)?;
            if refs.len() != paths.len() || committed["media_types"] != json!(types) {
                return Err(conflict());
            }
            for (path, r) in paths.iter().zip(refs) {
                match path.symlink_metadata() {
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                        if path.file_name()
                            != Path::new(r["path"].as_str().ok_or_else(storage)?).file_name()
                        {
                            return Err(invalid());
                        }
                    }
                    Ok(_) => {
                        let mut file = check_regular(path)?;
                        let mut h = Sha256::new();
                        let size = hash_file(&mut file, &mut h).map_err(|_| storage())?;
                        if r["sha256"] != format!("{:x}", h.finalize()) || r["size"] != size {
                            return Err(conflict());
                        }
                    }
                    Err(_) => return Err(invalid()),
                }
            }
            if !terminal {
                restore_native_media(root, refs)?;
            }
            return Ok(json!({"attachments_v1":committed}));
        }
    }
    let media = capture_native_media(root, staging, &paths, limit)?;
    Ok(json!({"attachments_v1":{"media":media,"media_types":types}}))
}
pub fn restore_attachments(root: &Path, payload: &Value) -> SessionResult<Value> {
    let Some(data) = payload.get("attachments_v1") else {
        return Ok(json!({}));
    };
    let refs = data["media"].as_array().ok_or_else(storage)?;
    let types = data["media_types"].as_array().ok_or_else(storage)?;
    if types.len() != refs.len() {
        return Err(storage());
    }
    let mut v = json!({"media_urls":restore_native_media(root,refs)?,"media_types":types});
    if types
        .iter()
        .any(|t| t.as_str().is_some_and(|s| s.starts_with("audio/")))
    {
        v["message_type"] = json!("audio")
    }
    Ok(v)
}
fn identities(media: &Value) -> Vec<Value> {
    media
        .as_array()
        .into_iter()
        .flatten()
        .map(|r| json!([r["sha256"], r["size"]]))
        .collect()
}
pub fn ingress_fingerprint(payload: &Value, raw: Option<&Value>) -> SessionResult<String> {
    let mut copy = payload.clone();
    let env = copy
        .get_mut("native_text_v1")
        .and_then(Value::as_object_mut)
        .ok_or_else(invalid)?;
    env.remove("ingress_sha256");
    if let Some(media) = env.get_mut("media") {
        *media = Value::Array(identities(media))
    }
    if let Some(raw) = raw {
        copy = json!({"payload":copy,"raw_message":raw})
    }
    let mut ascii = String::new();
    for code in canonical_dumps(&copy).encode_utf16() {
        if code <= 126 {
            ascii.push(code as u8 as char)
        } else {
            ascii.push_str(&format!("\\u{code:04x}"))
        }
    }
    Ok(format!("{:x}", Sha256::digest(ascii)))
}
pub fn reconcile_native_retry(
    repo: &impl AdmissionRepository,
    principal: &str,
    sid: &str,
    request: &str,
    mut payload: Value,
    raw: Option<&Value>,
    root: &Path,
) -> ResultRow<Value> {
    let Some(row) = repo.find(principal, sid, request)? else {
        return Ok(payload);
    };
    let retained = Value::Object(row.payload);
    let old = &retained["native_text_v1"];
    if !old.is_object() || !payload["native_text_v1"].is_object() {
        return Err(conflict().into());
    }
    let env = &mut payload["native_text_v1"];
    if let Some(stamp) = old.get("timestamp") {
        env["timestamp"] = stamp.clone()
    }
    let event = env["event"].as_object_mut().ok_or_else(invalid)?;
    event.remove("channel_context");
    if let Some(context) = old["event"].get("channel_context") {
        event.insert("channel_context".into(), context.clone());
    }
    if env["source"]["platform"] == "slack"
        && old["source"]["platform"] == "slack"
        && env["source"]["user_id"]
            .as_str()
            .is_some_and(|s| !s.is_empty())
        && env["source"]["user_id"] == old["source"]["user_id"]
        && env["provenance"].get("relay").is_none()
    {
        let source = env["source"].as_object_mut().ok_or_else(invalid)?;
        source.remove("user_name");
        if let Some(v) = old["source"].get("user_name") {
            source.insert("user_name".into(), v.clone());
        }
    }
    if old["ingress_sha256"] == ingress_fingerprint(&payload, raw)? {
        payload = retained.clone()
    } else if let Some(media) = old["media"].as_array().filter(|a| !a.is_empty()) {
        if identities(&payload["native_text_v1"]["media"]) == identities(&old["media"]) {
            payload["native_text_v1"]["media"] = Value::Array(media.clone())
        }
    }
    if row.status != AdmissionStatus::Terminal {
        if let Some(refs) = payload["native_text_v1"]["media"].as_array() {
            restore_native_media(root, refs)?;
        }
    }
    Ok(payload)
}

crate::native::patterns::compiled!(
    API_IMAGE_NAME_PATTERN,
    r#"\A(?:api_[0-9a-f]{32}\.(png|jpg|gif|webp))\z"#
);

crate::native::patterns::compiled!(
    TOOL_IMAGE_NAME_PATTERN,
    r#"\A(?:tool_[0-9a-f]{32}\.(png|jpg|gif|webp))\z"#
);

crate::native::patterns::compiled!(SHA256_NAME_PATTERN, r#"\A(?:[0-9a-f]{64})\z"#);

crate::native::inputs::fields! {
    Payload {
        native_text_v1 => {},
        text,
    }
}

pub const SWEEP_INTERVAL_S: usize = 3600;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Envelope {
        event => {},
        provenance => {},
        source => {},
    }
    Source {
        platform,
    }
}

crate::native::inputs::required! {
    Committed {
        media,
        media_types,
    }
    Data {
        media,
        media_types,
    }
    Envelope {
        media,
    }
    Item {
        mime,
        path,
    }
    Media {
        sha256,
        size,
    }
    Payload {
        native_text_v1,
        text,
    }
    Prior {
        user_name,
    }
    Reference {
        path,
        sha256,
        size,
    }
    Resolved {
        native_text_v1,
    }
    Retained {
        native_text_v1,
    }
    Row {
        payload,
        status,
    }
    Source {
        user_id,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Envelope {
        media ["media"],
    }
    Payload {
        native_text_v1 ["native_text_v1"],
    }
    Prior {
        user_name ["user_name"],
    }
    Retained {
        native_text_v1 ["native_text_v1"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    ApiTurn {
        history,
        media,
    }
    Prior {
        platform,
        user_id,
    }
    Retained {
        native_text_v1 => {},
    }
    Source {
        user_id,
    }
}

crate::native::inputs::edits! {
    Envelope {
        pop_ingress_sha256 remove ["ingress_sha256"] => null,
    }
}

crate::native::inputs::assign! {
    Envelope {
        set_media ["media"],
        set_source ["source"],
    }
    Restored {
        set_message_type ["message_type"],
    }
    Source {
        set_user_name ["user_name"],
    }
}

crate::native::inputs::checks! {
    Prior {
        platform_is_slack ["platform"] eq => "slack",
    }
    Source {
        has_user_id ["user_id"] truthy,
    }
}
