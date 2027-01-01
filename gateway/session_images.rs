//! Session attachment staging for authenticated, subscribed clients.
use super::{
    session_controls::{fields, invalid, AuthorityConnection, ControlResult},
    session_ingress_media::{private_dir, publish, sniff_image_mime, ATTACHMENT_LIMIT},
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::path::Path;
const MAX_IMAGE: usize = 25 * 1024 * 1024;
const MAX_MEDIA: usize = 64 * 1024 * 1024;
fn media_mime(ext: &str) -> Option<&'static str> {
    Some(match ext {
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "m4a" => "audio/mp4",
        "aac" => "audio/aac",
        "ogg" => "audio/ogg",
        "oga" => "audio/ogg",
        "opus" => "audio/opus",
        "flac" => "audio/flac",
        "weba" => "audio/webm",
        "aiff" => "audio/aiff",
        "aif" => "audio/aiff",
        "amr" => "audio/amr",
        "mp4" => "video/mp4",
        "m4v" => "video/mp4",
        "mov" => "video/quicktime",
        "mkv" => "video/x-matroska",
        "avi" => "video/x-msvideo",
        "mpeg" => "video/mpeg",
        "mpg" => "video/mpeg",
        "3gp" => "video/3gpp",
        "wmv" => "video/x-ms-wmv",
        "flv" => "video/x-flv",
        "webm" => "video/webm",
        _ => return None,
    })
}
fn decode(raw: &str, media: bool) -> ControlResult<Vec<u8>> {
    let limit = if media { MAX_MEDIA } else { MAX_IMAGE };
    let data = if let Some(url) = raw.trim().strip_prefix("data:") {
        let (head, body) = url.split_once(',').ok_or_else(invalid)?;
        if !head.ends_with(";base64") || (!media && !head.starts_with("image/")) {
            return Err(invalid());
        }
        body
    } else {
        raw.trim()
    };
    let mut out = Vec::new();
    let mut buf = 0u16;
    let mut bits = 0;
    let mut pad = 0;
    for b in data.bytes().filter(|b| !b.is_ascii_whitespace()) {
        if b == b'=' {
            pad += 1;
            if pad > 2 {
                return Err(invalid());
            }
            continue;
        }
        if pad > 0 {
            return Err(invalid());
        }
        let n = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return Err(invalid()),
        };
        buf = (buf << 6) | u16::from(n);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buf >> bits) as u8);
            if out.len() > limit {
                return Err(invalid());
            }
        }
    }
    if out.is_empty()
        || !matches!((bits, pad), (0, 0) | (2, 1) | (4, 2))
        || buf & ((1u16 << bits) - 1) != 0
    {
        return Err(invalid());
    }
    Ok(out)
}
/// The host's local classifier verifies media bytes. It must not fetch a URL.
pub fn attach_bytes(
    c: &mut AuthorityConnection,
    cache: &Path,
    p: &Value,
    media: bool,
    explicit: bool,
    classify: impl FnOnce(&[u8], &str) -> Option<&'static str>,
) -> ControlResult {
    fields(
        p,
        &[
            "session_id",
            "profile",
            "content_base64",
            "data",
            "filename",
            "ext",
        ],
    )?;
    if !p
        .as_object()
        .ok_or_else(invalid)?
        .values()
        .all(Value::is_string)
    {
        return Err(invalid());
    }
    let sid = c.session(p, "session:submit")?;
    if !explicit && c.staged(sid).len() >= ATTACHMENT_LIMIT {
        return Err(invalid());
    }
    let raw = p["content_base64"]
        .as_str()
        .filter(|s| !s.is_empty())
        .or_else(|| p["data"].as_str())
        .ok_or_else(invalid)?;
    let data = decode(raw, media)?;
    let extension = p["ext"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.trim_start_matches('.'))
        .or_else(|| Path::new(p["filename"].as_str()?).extension()?.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let (kind, ext, mime) = if media {
        let mime = media_mime(&extension).ok_or_else(invalid)?;
        let kind = classify(&data, &extension).ok_or_else(invalid)?;
        if !matches!(kind, "audio" | "video") || !mime.starts_with(kind) {
            return Err(invalid());
        }
        (kind, extension.as_str(), mime)
    } else {
        let mime = sniff_image_mime(&data).ok_or_else(invalid)?;
        let ext = match mime {
            "image/png" => "png",
            "image/jpeg" => "jpg",
            "image/gif" => "gif",
            "image/webp" => "webp",
            _ => return Err(invalid()),
        };
        ("image", ext, mime)
    };
    let mut h = Sha256::new();
    h.update(c.profile().as_bytes());
    h.update([0]);
    h.update(sid.as_bytes());
    h.update([0]);
    h.update(&data);
    let prefix = if media { "clip" } else { "upload" };
    let name = format!("{prefix}_{:x}.{ext}", h.finalize());
    let path = private_dir(cache)?.join(&name);
    publish(&path, &data)?;
    let mut count = 1;
    if !explicit {
        c.stage_image(sid, json!({"path":path,"mime":mime}))?;
        count = c.staged(sid).len();
    }
    let mut result = json!({"attached":true,"path":path,"mime":mime,"name":name,"count":count,
        "remainder":"","text":format!("[User attached {kind}: {name}]"),"bytes":data.len()});
    if media {
        result["kind"] = json!(kind)
    }
    Ok(result)
}

crate::native::inputs::fields! {
    Params {
        content_base64,
        data || "",
        ext => "",
    }
}

crate::native::inputs::required! {
    Result {
        mime,
        path,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Params {
        content_base64_or_data ["content_base64", "data"],
    }
}

crate::native::inputs::assign! {
    Result {
        set_count ["count"],
    }
}

crate::native::inputs::normalized! {
    Params {
        ext_strip_lower ["ext"] trim_lower false false => "",
    }
}
