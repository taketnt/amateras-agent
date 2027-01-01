pub fn sanitize_filename(raw: &str) -> String {
    let name = raw.trim().rsplit(['/', '\\']).next().unwrap_or("");
    let mut out = String::new();
    let mut previous = false;
    for c in name.chars() {
        if c.is_control() {
            if !previous {
                out.push('_')
            }
        } else {
            out.push(c)
        }
        previous = c.is_control()
    }
    let out = out.trim().trim_matches('.');
    if out.is_empty() {
        "pasted-image".into()
    } else {
        out.into()
    }
}
pub fn extension(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        return Some(".webp");
    }
    for (sig, ext) in [
        (b"\x89PNG\r\n\x1a\n".as_slice(), ".png"),
        (b"\xff\xd8\xff", ".jpg"),
        (b"GIF87a", ".gif"),
        (b"GIF89a", ".gif"),
        (b"BM", ".bmp"),
    ] {
        if bytes.starts_with(sig) {
            return Some(ext);
        }
    }
    None
}

pub fn matches_chat_image_allowed_extensions(value: &str) -> bool {
    matches!(value, ".png" | ".jpg" | ".jpeg" | ".gif" | ".webp" | ".bmp")
}

pub const HEIF_MAX_DECODE_PIXELS: usize = 100_000_000;
pub const HEIF_MAX_EDGE: usize = 2048;
use crate::hermes_cli::web_upload_limit::CHAT_IMAGE_MAX_BYTES;
use std::borrow::Cow;

pub fn decode_base64(encoded: &str, limit: usize) -> Result<Vec<u8>, u16> {
    if encoded.len() > limit.div_ceil(3).saturating_mul(4) {
        return Err(413);
    }
    if encoded.len() % 4 != 0 {
        return Err(400);
    }
    let core = encoded.trim_end_matches('=');
    if encoded.len() - core.len() > 2 {
        return Err(400);
    }
    let decoded = core.len() / 4 * 3 + (core.len() % 4 * 6) / 8;
    if decoded > limit {
        return Err(413);
    }
    let mut out = Vec::with_capacity(decoded);
    let mut bits = 0;
    let mut buffer = 0u16;
    for b in core.bytes() {
        let value = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return Err(400),
        };
        buffer = (buffer << 6) | u16::from(value);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buffer >> bits) as u8)
        }
    }
    Ok(out)
}
pub fn decode_data_url(raw: &str, limit: usize) -> Result<(Vec<u8>, &str), u16> {
    let (header, payload) = raw
        .trim()
        .strip_prefix("data:")
        .and_then(|s| s.split_once(','))
        .ok_or(400u16)?;
    let mut parts = header.split(';');
    let mime = parts.next().unwrap_or_default();
    if !parts.any(|p| p == "base64") || mime.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(400);
    }
    Ok((
        decode_base64(
            payload,
            limit.min(crate::hermes_cli::web_server::MANAGED_FILE_MAX_BYTES),
        )?,
        if mime.is_empty() {
            "application/octet-stream"
        } else {
            mime
        },
    ))
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Container {
    Heic,
    Avif,
}
pub fn container(bytes: &[u8]) -> Option<Container> {
    if bytes.get(4..8) != Some(b"ftyp") {
        return None;
    }
    let major = bytes.get(8..12)?;
    let size = u32::from_be_bytes(bytes[..4].try_into().ok()?) as usize;
    let end = size.clamp(16, 64).min(bytes.len());
    let mut found = None;
    for brand in
        std::iter::once(major).chain(bytes.get(16..end).unwrap_or_default().chunks_exact(4))
    {
        match brand {
            b"avif" | b"avis" | b"av01" => return Some(Container::Avif),
            b"heic" | b"heix" | b"heim" | b"heis" | b"hevc" | b"hevx" | b"mif1" | b"msf1" => {
                found = Some(Container::Heic)
            }
            _ => (),
        }
    }
    found
}
pub const HEIF_DOWNSCALE_PIXELS: usize = 4_000_000;
pub fn dimensions(width: usize, height: usize) -> Result<(usize, usize), u16> {
    let pixels = width.checked_mul(height).ok_or(413u16)?;
    if pixels == 0 {
        return Err(400);
    }
    if pixels > HEIF_MAX_DECODE_PIXELS {
        return Err(413);
    }
    let edge = width.max(height);
    if pixels <= HEIF_DOWNSCALE_PIXELS || edge <= HEIF_MAX_EDGE {
        return Ok((width, height));
    }
    let scale = |n: usize| ((n * HEIF_MAX_EDGE + edge / 2) / edge).max(1);
    Ok((scale(width), scale(height)))
}
/// Read dimensions from metadata before allocating decoded pixels.
pub trait ImageCodec {
    fn size(&self, _kind: Container, _raw: &[u8]) -> Result<(usize, usize), u16> {
        Err(400)
    }
    fn png(&self, _kind: Container, _raw: &[u8], _size: (usize, usize)) -> Result<Vec<u8>, u16> {
        Err(400)
    }
}
impl ImageCodec for () {}
pub struct Image<'a> {
    pub bytes: Cow<'a, [u8]>,
    pub mime: &'a str,
    pub ext: &'static str,
}
pub fn check_image<'a>(
    data: &'a [u8],
    mime: &'a str,
    codec: &dyn ImageCodec,
) -> Result<Image<'a>, u16> {
    if !mime
        .get(..6)
        .is_some_and(|s| s.eq_ignore_ascii_case("image/"))
        || mime.chars().any(char::is_control)
    {
        return Err(400);
    }
    if data.len() > CHAT_IMAGE_MAX_BYTES {
        return Err(413);
    }
    let converted = match extension(data) {
        Some(".bmp") => bmp_to_png(data)?,
        Some(ext) => {
            return Ok(Image {
                bytes: Cow::Borrowed(data),
                mime,
                ext,
            })
        }
        None => {
            let kind = container(data).ok_or(400u16)?;
            let (w, h) = codec.size(kind, data)?;
            let size = dimensions(w, h)?;
            let png = codec.png(kind, data, size)?;
            if extension(&png) != Some(".png")
                || png.get(12..16) != Some(b"IHDR")
                || png.get(16..20) != Some(&(size.0 as u32).to_be_bytes())
                || png.get(20..24) != Some(&(size.1 as u32).to_be_bytes())
            {
                return Err(400);
            }
            png
        }
    };
    if converted.len() > CHAT_IMAGE_MAX_BYTES {
        return Err(413);
    }
    Ok(Image {
        bytes: Cow::Owned(converted),
        mime: "image/png",
        ext: ".png",
    })
}

// Write a portable RGB PNG for uncompressed Windows 24/32-bit bitmaps.
// Stored DEFLATE blocks avoid an additional image codec dependency.
fn png_chunk(out: &mut Vec<u8>, kind: &[u8; 4], raw: &[u8]) {
    out.extend_from_slice(&(raw.len() as u32).to_be_bytes());
    out.extend_from_slice(kind);
    out.extend_from_slice(raw);
    let mut crc = u32::MAX;
    for b in kind.iter().chain(raw) {
        crc ^= u32::from(*b);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb88320 & 0u32.wrapping_sub(crc & 1))
        }
    }
    out.extend_from_slice(&(!crc).to_be_bytes())
}
pub fn bmp_to_png(data: &[u8]) -> Result<Vec<u8>, u16> {
    if !data.starts_with(b"BM") || data.len() < 54 {
        return Err(400);
    }
    if data.len() > CHAT_IMAGE_MAX_BYTES {
        return Err(413);
    }
    let word = |p: usize| u32::from_le_bytes([data[p], data[p + 1], data[p + 2], data[p + 3]]);
    let start = word(10) as usize;
    let dib = word(14) as usize;
    let width = word(18) as i32;
    let height = word(22) as i32;
    if dib < 40
        || start < 14usize.saturating_add(dib)
        || width <= 0
        || height == 0
        || data[26..28] != [1, 0]
        || word(30) != 0
    {
        return Err(400);
    }
    let step = match &data[28..30] {
        [24, 0] => 3,
        [32, 0] => 4,
        _ => return Err(400),
    };
    let w = width as usize;
    let h = height.unsigned_abs() as usize;
    let total = w.checked_mul(h).ok_or(413u16)?;
    if total > CHAT_IMAGE_MAX_BYTES / 3 || h > CHAT_IMAGE_MAX_BYTES - total * 3 {
        return Err(413);
    }
    let stride = (w * step).next_multiple_of(4);
    if start > data.len() || stride * h > data.len() - start {
        return Err(400);
    }
    let mut raw = Vec::with_capacity(total * 3 + h);
    for y in 0..h {
        let row = if height > 0 { h - 1 - y } else { y };
        let from = start + row * stride;
        raw.push(0);
        for pixel in data[from..from + w * step].chunks_exact(step) {
            raw.extend_from_slice(&[pixel[2], pixel[1], pixel[0]])
        }
    }
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut ihdr = width.to_be_bytes().to_vec();
    ihdr.extend_from_slice(&(h as u32).to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
    png_chunk(&mut out, b"IHDR", &ihdr);
    let mut stream = vec![0x78, 1];
    let mut blocks = raw.chunks(65535).peekable();
    let (mut a, mut b) = (1u32, 0u32);
    while let Some(block) = blocks.next() {
        stream.push(u8::from(blocks.peek().is_none()));
        let len = block.len() as u16;
        stream.extend_from_slice(&len.to_le_bytes());
        stream.extend_from_slice(&(!len).to_le_bytes());
        stream.extend_from_slice(block);
        for v in block {
            a = (a + u32::from(*v)) % 65521;
            b = (b + a) % 65521;
        }
    }
    stream.extend_from_slice(&((b << 16) | a).to_be_bytes());
    png_chunk(&mut out, b"IDAT", &stream);
    png_chunk(&mut out, b"IEND", &[]);
    Ok(out)
}
