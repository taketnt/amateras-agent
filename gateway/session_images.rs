//! Session attachment staging for authenticated, subscribed clients.
use super::{
    session_controls::{denied, fields, invalid, text, AuthorityConnection, ControlResult},
    session_ingress_media::{
        private_dir, publish, read_staged, sniff_image_mime, ATTACHMENT_LIMIT,
    },
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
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
        .unwrap_or_default();
    let staged = store(
        cache,
        c.profile(),
        sid,
        data,
        media.then_some(extension),
        classify,
    )?;
    staged.queue(c, sid, explicit, "")
}

fn classify_clip(
    data: &[u8],
    extension: &str,
    probe: impl FnOnce(&[u8], &str) -> Option<&'static str>,
) -> ControlResult<(&'static str, String)> {
    let mime = media_mime(extension).ok_or_else(invalid)?;
    let kind = probe(data, extension).ok_or_else(invalid)?;
    if !matches!(kind, "audio" | "video") {
        return Err(invalid());
    }
    if mime.starts_with(kind) {
        return Ok((kind, mime.into()));
    }
    if matches!(extension, "mp4" | "webm" | "ogg" | "3gp" | "mkv") {
        return Ok((kind, format!("{kind}/{extension}")));
    }
    Err(invalid())
}

fn address(profile: &str, sid: &str, data: &[u8], media: bool, ext: &str) -> String {
    let mut h = Sha256::new();
    h.update(profile.as_bytes());
    h.update([0]);
    h.update(sid.as_bytes());
    h.update([0]);
    h.update(data);
    let prefix = if media { "clip" } else { "upload" };
    format!("{prefix}_{:x}.{ext}", h.finalize())
}

struct Staged {
    path: PathBuf,
    kind: &'static str,
    mime: String,
    bytes: usize,
    size: Option<(u32, u32)>,
}
impl Staged {
    fn reference(&self) -> Value {
        json!({"path":self.path,"mime":self.mime})
    }
    fn queue(
        &self,
        c: &mut AuthorityConnection,
        sid: &str,
        explicit: bool,
        remainder: &str,
    ) -> ControlResult {
        let name = self
            .path
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or_else(invalid)?;
        let mut count = 1;
        if !explicit {
            c.stage_image(sid, self.reference())?;
            count = c.staged(sid).len();
        }
        let text = if remainder.is_empty() {
            format!("[User attached {}: {name}]", self.kind)
        } else {
            remainder.to_owned()
        };
        let mut result = json!({"attached":true,"path":self.path,"mime":self.mime,"name":name,"count":count,
            "remainder":remainder,"text":text,"bytes":self.bytes});
        if self.kind != "image" {
            result["kind"] = json!(self.kind)
        }
        if let Some((w, h)) = self.size {
            result["width"] = json!(w);
            result["height"] = json!(h);
            result["token_estimate"] =
                json!(u64::from(w.div_ceil(512)) * u64::from(h.div_ceil(512)) * 85);
        }
        Ok(result)
    }
}
fn store(
    cache: &Path,
    profile: &str,
    sid: &str,
    mut data: Vec<u8>,
    clip: Option<&str>,
    probe: impl FnOnce(&[u8], &str) -> Option<&'static str>,
) -> ControlResult<Staged> {
    let (kind, ext, mime, size) = if let Some(extension) = clip {
        let ext = extension.to_ascii_lowercase();
        let (kind, mime) = classify_clip(&data, &ext, probe)?;
        (kind, ext, mime, None)
    } else {
        if data.starts_with(b"BM") {
            data = crate::hermes_cli::web_routers::chat_image_decode::bmp_to_png(&data)
                .map_err(|_| invalid())?;
            if data.len() > MAX_IMAGE {
                return Err(invalid());
            }
        }
        let mime = sniff_image_mime(&data).ok_or_else(invalid)?;
        let ext = match mime {
            "image/png" => "png",
            "image/jpeg" => "jpg",
            "image/gif" => "gif",
            "image/webp" => "webp",
            _ => return Err(invalid()),
        };
        ("image", ext.into(), mime.into(), image_size(&data))
    };
    let name = address(profile, sid, &data, clip.is_some(), &ext);
    let path = private_dir(cache)?.join(name);
    publish(&path, &data)?;
    Ok(Staged {
        path,
        kind,
        mime,
        bytes: data.len(),
        size,
    })
}

/// Read optional preview dimensions without decoding pixels. Truncated
/// headers can still be staged by signature but don't get a size estimate.
pub fn image_size(b: &[u8]) -> Option<(u32, u32)> {
    let le = |i| {
        Some(u32::from(u16::from_le_bytes(
            b.get(i..i + 2)?.try_into().ok()?,
        )))
    };
    let word = |i| Some(u32::from_be_bytes(b.get(i..i + 4)?.try_into().ok()?));
    let dims = match sniff_image_mime(b)? {
        "image/png" if word(8)? == 13 && b.get(12..16)? == b"IHDR" => (word(16)?, word(20)?),
        "image/gif" => (le(6)?, le(8)?),
        "image/webp" => match b.get(12..16)? {
            b"VP8X" => {
                let triple = |i: usize| Some(le(i)? + (u32::from(*b.get(i + 2)?) << 16) + 1);
                (triple(24)?, triple(27)?)
            }
            b"VP8L" if *b.get(20)? == 0x2f => {
                let n = u32::from_le_bytes(b.get(21..25)?.try_into().ok()?);
                ((n & 0x3fff) + 1, ((n >> 14) & 0x3fff) + 1)
            }
            b"VP8 " if b.get(23..26)? == [0x9d, 1, 0x2a] => (le(26)? & 0x3fff, le(28)? & 0x3fff),
            _ => return None,
        },
        "image/jpeg" => jpeg_size(b)?,
        _ => return None,
    };
    (dims.0 > 0 && dims.1 > 0).then_some(dims)
}
fn jpeg_size(mut b: &[u8]) -> Option<(u32, u32)> {
    b = b.get(2..)?;
    loop {
        if *b.first()? != 0xff {
            return None;
        }
        while b.first() == Some(&0xff) {
            b = &b[1..]
        }
        let (&marker, rest) = b.split_first()?;
        b = rest;
        match marker {
            0 | 0xd9 | 0xda => return None,
            1 | 0xd0..=0xd8 => continue,
            _ => {}
        }
        let n = usize::from(u16::from_be_bytes(b.get(..2)?.try_into().ok()?));
        if n < 2 {
            return None;
        }
        let segment = b.get(..n)?;
        if matches!(marker,0xc0..=0xc3|0xc5..=0xc7|0xc9..=0xcb|0xcd..=0xcf) {
            let read = |i| {
                Some(u32::from(u16::from_be_bytes(
                    segment.get(i..i + 2)?.try_into().ok()?,
                )))
            };
            return Some((read(5)?, read(3)?));
        }
        b = &b[n..];
    }
}
/// Host-selected capture directory and local stream inspection. This value
/// belongs to one subscription. Wire paths are lookup keys, never file grants.
pub struct SessionMedia {
    cache: PathBuf,
    probe: StreamProbe,
    selected: std::collections::HashMap<String, Staged>,
}
pub type StreamProbe = fn(&[u8], &str) -> Option<&'static str>;

impl SessionMedia {
    pub fn new(cache: &Path, probe: StreamProbe) -> ControlResult<Self> {
        if !cache.is_absolute() || cache.to_str().is_none() {
            return Err(invalid());
        }
        Ok(Self {
            cache: private_dir(cache)?,
            probe,
            selected: Default::default(),
        })
    }

    /// Snapshot a local picker selection or an authenticated web upload.
    /// Subsequent writes at the source cannot change a queued prompt.
    pub fn select(
        &mut self,
        c: &AuthorityConnection,
        sid: &str,
        path: &Path,
        media: bool,
    ) -> ControlResult {
        c.session(&json!({"session_id":sid}), "session:submit")?;
        let key = path.to_str().ok_or_else(invalid)?;
        if self.selected.len() >= 64 && !self.selected.contains_key(key) {
            return Err(invalid());
        }
        let ext = if media {
            Some(
                path.extension()
                    .and_then(|v| v.to_str())
                    .ok_or_else(invalid)?,
            )
        } else {
            None
        };
        let parent = path.parent().ok_or_else(invalid)?;
        let data = read_staged(
            path,
            parent,
            if media { MAX_MEDIA } else { MAX_IMAGE } as u64,
        )?;
        let item = store(&self.cache, c.profile(), sid, data, ext, self.probe)?;
        let reference = item.reference();
        self.selected.insert(key.to_owned(), item);
        Ok(reference)
    }

    pub fn forget(&mut self, path: &Path) -> bool {
        path.to_str()
            .is_some_and(|s| self.selected.remove(s).is_some())
    }

    fn resolve(&self, raw: &str) -> ControlResult<(&Staged, String)> {
        let raw = raw.trim();
        // Resolve the longest exact picker entry before treating trailing
        // text as a caption. Quoted paths can themselves contain spaces.
        let mut best = None;
        for (key, item) in &self.selected {
            for prefix in [
                key.clone(),
                format!("\"{key}\""),
                format!("'{key}'"),
                key.replace(' ', "\\ "),
            ] {
                if let Some(rest) = raw.strip_prefix(&prefix) {
                    if (rest.is_empty() || rest.starts_with(char::is_whitespace))
                        && best.as_ref().is_none_or(|(len, _, _)| *len < prefix.len())
                    {
                        best = Some((prefix.len(), item, rest.trim().to_owned()));
                    }
                }
            }
        }
        best.map(|(_, item, tail)| (item, tail)).ok_or_else(denied)
    }

    pub fn attach(
        &self,
        c: &mut AuthorityConnection,
        method: &str,
        p: &Value,
        explicit: bool,
    ) -> ControlResult {
        let sid = c.session(p, "session:submit")?;
        let media = matches!(method, "media.attach" | "media.attach_bytes");
        match method {
            "image.detach" => c.unstage(p),
            "image.attach_bytes" | "media.attach_bytes" => {
                attach_bytes(c, &self.cache, p, media, explicit, self.probe)
            }
            "image.attach" | "media.attach" => {
                fields(p, &["session_id", "profile", "path"])?;
                let (item, tail) = self.resolve(text(&p["path"])?)?;
                if (item.kind == "image") == media {
                    return Err(invalid());
                }
                self.verify(c, sid, &item.reference())?;
                let mut result = item.queue(c, sid, explicit, &tail)?;
                if !media {
                    result.as_object_mut().ok_or_else(invalid)?.remove("mime");
                }
                Ok(result)
            }
            _ => Err(invalid()),
        }
    }

    fn verify(&self, c: &AuthorityConnection, sid: &str, item: &Value) -> ControlResult<()> {
        if item.as_object().is_none_or(|m| m.len() != 2) {
            return Err(invalid());
        }
        let path = Path::new(text(&item["path"])?);
        let mime = text(&item["mime"])?;
        let name = path
            .file_name()
            .and_then(|v| v.to_str())
            .ok_or_else(invalid)?;
        let ext = path
            .extension()
            .and_then(|v| v.to_str())
            .ok_or_else(invalid)?;
        let media = !mime.starts_with("image/");
        let prefix = if media { "clip_" } else { "upload_" };
        let hash = name
            .strip_prefix(prefix)
            .and_then(|v| v.split_once('.'))
            .ok_or_else(invalid)?
            .0;
        if hash.len() != 64
            || !hash.bytes().all(|b| b.is_ascii_hexdigit())
            || self.cache.join(name).as_os_str() != path.as_os_str()
        {
            return Err(denied());
        }
        let data = read_staged(
            path,
            &self.cache,
            if media { MAX_MEDIA } else { MAX_IMAGE } as u64,
        )?;
        if name != address(c.profile(), sid, &data, media, ext) {
            return Err(denied());
        }
        if media {
            if classify_clip(&data, ext, self.probe)?.1 != mime {
                return Err(invalid());
            }
        } else if sniff_image_mime(&data) != Some(mime) {
            return Err(invalid());
        }
        Ok(())
    }

    /// Publish one rendered page without altering the pending selection.
    /// The caller commits the entire set only after all pages are stored.
    pub(crate) fn pdf_page(
        &self,
        c: &AuthorityConnection,
        sid: &str,
        number: u32,
        png: Vec<u8>,
    ) -> ControlResult {
        c.session(&json!({"session_id":sid}), "session:submit")?;
        if png.len() > MAX_IMAGE || sniff_image_mime(&png) != Some("image/png") {
            return Err(invalid());
        }
        let (w, h) = image_size(&png).ok_or_else(invalid)?;
        let item = store(&self.cache, c.profile(), sid, png, None, self.probe)?;
        let name = item
            .path
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or_else(invalid)?;
        let estimate = u64::from(w.div_ceil(512)) * u64::from(h.div_ceil(512)) * 85;
        Ok(
            json!({"path":item.path,"page":number,"width":w,"height":h,"name":name,"token_estimate":estimate}),
        )
    }

    /// Retain only the named attachments. Check the bytes of the copy as well
    /// as the source so a staging replacement cannot change the chosen input.
    pub(crate) fn capture_side(
        &self,
        c: &AuthorityConnection,
        p: &Value,
        root: &Path,
        limit: u64,
    ) -> ControlResult {
        use super::session_ingress_media::admit_attachments;
        let sid = c.session(p, "session:submit")?;
        let prepared = self.prepare(c, p)?;
        let record = admit_attachments(root, &self.cache, &prepared["attachments"], limit, None)?;
        for (reference, mime) in record["attachments_v1"]["media"]
            .as_array()
            .ok_or_else(invalid)?
            .iter()
            .zip(
                record["attachments_v1"]["media_types"]
                    .as_array()
                    .ok_or_else(invalid)?,
            )
        {
            let path = Path::new(text(&reference["path"])?);
            let ext = path
                .extension()
                .and_then(|s| s.to_str())
                .ok_or_else(invalid)?;
            let bytes = read_staged(
                path,
                &root.join(text(&reference["sha256"])?),
                reference["size"].as_u64().ok_or_else(invalid)?,
            )?;
            let name = address(
                c.profile(),
                sid,
                &bytes,
                !text(mime)?.starts_with("image/"),
                ext,
            );
            if path.file_name().and_then(|v| v.to_str()) != Some(&name) {
                return Err(denied());
            }
        }
        Ok(record)
    }

    /// Convert approved web paths into the same immutable references as
    /// inline uploads. The host can pass these to admit_attachments.
    pub fn prepare(&self, c: &AuthorityConnection, p: &Value) -> ControlResult {
        let sid = c.session(p, "session:submit")?;
        let mut out = p.clone();
        if let Some(input) = p.get("attachments").filter(|v| !v.is_null()) {
            let entries = input
                .as_array()
                .filter(|a| !a.is_empty() && a.len() <= ATTACHMENT_LIMIT)
                .ok_or_else(invalid)?;
            let mut refs = Vec::with_capacity(entries.len());
            for item in entries {
                fields(item, &["path", "mime"])?;
                let mut reference = item.clone();
                if let Some(picked) = self.selected.get(text(&item["path"])?) {
                    if item["mime"] != picked.mime {
                        return Err(invalid());
                    }
                    reference = picked.reference();
                }
                if !refs.contains(&reference) {
                    self.verify(c, sid, &reference)?;
                }
                refs.push(reference)
            }
            out["attachments"] = Value::Array(refs)
        }
        Ok(out)
    }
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
