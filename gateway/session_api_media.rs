//! Content-addressed API image capture under a private profile media root.
use crate::{
    persistence::{
        authority::admissions::{AdmissionRepository, ResultRow},
        core::errors::AuthorityRefusal,
    },
    session_rules::api_payloads::{data_url_bytes, RETAINED},
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

const IMAGE_LIMIT: usize = 10;
fn invalid() -> AuthorityRefusal {
    AuthorityRefusal::new("invalid_params")
}
pub(super) fn sniff(bytes: &[u8]) -> Option<(&'static str, &'static str)> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some(("image/png", ".png"))
    } else if bytes.starts_with(b"\xff\xd8\xff") {
        Some(("image/jpeg", ".jpg"))
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some(("image/gif", ".gif"))
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(&b"WEBP"[..]) {
        Some(("image/webp", ".webp"))
    } else {
        None
    }
}
fn urls(content: &Value) -> impl Iterator<Item = &str> {
    content
        .as_array()
        .into_iter()
        .flatten()
        .filter(|p| p["type"] == "image_url")
        .map(|p| p["image_url"]["url"].as_str().unwrap_or_default())
}
fn publish(target: &Path, bytes: &[u8]) -> io::Result<()> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let tmp = target.with_extension(format!(
        "{}.{}.tmp",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = opts.open(&tmp)?;
    let result = (|| {
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        match fs::hard_link(&tmp, target) {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Ok(()),
            other => other,
        }
    })();
    let _ = fs::remove_file(tmp);
    result
}
fn load(root: &Path, r: &Value) -> Option<(PathBuf, Vec<u8>)> {
    let digest = r["sha256"].as_str()?;
    if digest.len() != 64 || !digest.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let path = PathBuf::from(r["path"].as_str()?);
    let parent = root.canonicalize().ok()?.join(digest);
    if path.parent() != Some(parent.as_path()) || path.canonicalize().ok()? != path {
        return None;
    }
    let meta = path.symlink_metadata().ok()?;
    if !meta.is_file() || meta.len() != r["size"].as_u64()? {
        return None;
    }
    let data = fs::read(&path).ok()?;
    if format!("{:x}", Sha256::digest(&data)) != digest || sniff(&data).is_none() {
        return None;
    }
    Some((path, data))
}
pub fn commit_api_images(
    root: &Path,
    content: &Value,
    limit: usize,
) -> Result<Vec<Value>, AuthorityRefusal> {
    let mut images = Vec::new();
    let mut total = 0usize;
    for url in urls(content) {
        if !url
            .get(..5)
            .is_some_and(|s| s.eq_ignore_ascii_case("data:"))
        {
            continue;
        }
        if images.len() >= IMAGE_LIMIT {
            return Err(invalid());
        }
        if limit > 0 && url.len() > limit.saturating_mul(2).saturating_add(256) {
            return Err(invalid());
        }
        let (_, bytes) = data_url_bytes(url).ok_or_else(invalid)?;
        total = total.checked_add(bytes.len()).ok_or_else(invalid)?;
        if limit > 0 && total > limit {
            return Err(invalid());
        }
        let (_, ext) = sniff(&bytes).ok_or_else(invalid)?;
        images.push((ext, bytes))
    }
    let mut refs = Vec::new();
    if images.is_empty() {
        return Ok(refs);
    }
    fs::create_dir_all(root).map_err(|_| invalid())?;
    let root = root.canonicalize().map_err(|_| invalid())?;
    for (ext, bytes) in images {
        let hash = format!("{:x}", Sha256::digest(&bytes));
        let folder = root.join(&hash);
        fs::create_dir_all(&folder).map_err(|_| invalid())?;
        if folder.canonicalize().map_err(|_| invalid())? != folder {
            return Err(invalid());
        }
        let path = folder.join(format!("api_{}{ext}", &hash[..32]));
        if !path.exists() {
            publish(&path, &bytes).map_err(|_| invalid())?
        }
        let r = json!({"path":path,"sha256":hash,"size":bytes.len()});
        load(&root, &r).ok_or_else(invalid)?;
        refs.push(r);
    }
    Ok(refs)
}
pub fn restore_api_images(
    root: &Path,
    content: &Value,
    media: &[Value],
) -> Result<Value, AuthorityRefusal> {
    let mut refs = media.iter();
    let mut hints = vec![];
    for url in urls(content) {
        if let Some((_, data)) = data_url_bytes(url) {
            let (path, kept) = load(root, refs.next().ok_or_else(invalid)?).ok_or_else(invalid)?;
            if kept != data {
                return Err(invalid());
            }
            hints.push(format!("[Image attached at: {}]", path.display()))
        } else {
            hints.push(format!("[Image attached: {url}]"))
        }
    }
    if hints.is_empty() {
        return Ok(content.clone());
    }
    let mut parts = content.as_array().ok_or_else(invalid)?.clone();
    let i = parts
        .iter()
        .position(|p| p["type"] == "text")
        .unwrap_or_else(|| {
            parts.insert(
                0,
                json!({"type":"text","text":"What do you see in this image?"}),
            );
            0
        });
    let text = parts[i]["text"].as_str().ok_or_else(invalid)?;
    let message = format!("{text}\n\n{}", hints.join("\n"));
    parts[i]["text"] = Value::String(message);
    Ok(Value::Array(parts))
}
pub(super) fn encode(bytes: &[u8]) -> String {
    const ABC: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let word = u32::from_be_bytes([
            0,
            chunk[0],
            chunk.get(1).copied().unwrap_or(0),
            chunk.get(2).copied().unwrap_or(0),
        ]);
        for i in 0..4 {
            out.push(if i > chunk.len() {
                '='
            } else {
                ABC[((word >> (18 - i * 6)) & 63) as usize] as char
            })
        }
    }
    out
}
pub fn rehydrate_api_images(root: &Path, content: &Value, media: &[Value]) -> Value {
    let mut out = content.clone();
    for part in out.as_array_mut().into_iter().flatten() {
        if part["type"] != "image_url" {
            continue;
        }
        let Some(digest) = part["image_url"]["url"]
            .as_str()
            .and_then(|u| u.strip_prefix(RETAINED))
        else {
            continue;
        };
        let image = media
            .iter()
            .find(|r| r["sha256"] == digest)
            .and_then(|r| load(root, r))
            .and_then(|(_, data)| {
                Some(format!("data:{};base64,{}", sniff(&data)?.0, encode(&data)))
            });
        if let Some(url) = image {
            part["image_url"]["url"] = Value::String(url)
        } else {
            *part = json!({"type":"text","text":"[Image no longer retained]"})
        }
    }
    out
}
pub fn compact_settled_api_payloads(
    repo: &impl AdmissionRepository,
    admission_id: Option<&str>,
) -> ResultRow<usize> {
    let ids = match admission_id {
        Some(id) => vec![id.to_owned()],
        None => repo.api_compaction_candidates()?,
    };
    if ids.is_empty() {
        Ok(0)
    } else {
        repo.compact_api_payloads(&ids)
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Part {
        image_url || {},
        type_field ["type"],
    }
}

crate::native::inputs::required! {
    Part {
        image_url,
    }
    Reference {
        sha256,
    }
    Text {
        text,
    }
}

crate::native::inputs::assign! {
    Text {
        set_text ["text"],
    }
}

crate::native::inputs::checks! {
    Part {
        type_is_image_url ["type"] eq => "image_url",
        type_is_text ["type"] eq => "text",
    }
}
