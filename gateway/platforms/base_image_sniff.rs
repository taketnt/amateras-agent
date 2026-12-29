//! A signature check for inbound media. This does not decode or validate pixels.
pub fn looks_like_image(data: &[u8]) -> bool {
    if data.len() < 4 {
        return false;
    }
    if data.starts_with(b"\x89PNG\r\n\x1a\n")
        || data.starts_with(b"\xff\xd8\xff")
        || data.starts_with(b"GIF87a")
        || data.starts_with(b"GIF89a")
        || data.starts_with(b"BM")
        || data.starts_with(b"RIFF") && data.get(8..12) == Some(&b"WEBP"[..])
    {
        return true;
    }
    let size = u32::from_be_bytes([data[0], data[1], data[2], data[3]]) as usize;
    size >= 16
        && size <= data.len()
        && &data[4..8] == b"ftyp"
        && matches!(
            &data[8..12],
            b"avif"
                | b"avis"
                | b"heic"
                | b"heix"
                | b"hevc"
                | b"hevx"
                | b"mif1"
                | b"msf1"
                | b"heim"
                | b"heis"
        )
}
