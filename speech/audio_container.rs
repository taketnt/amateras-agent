//! Byte signatures used by speech and attachment staging.
pub fn sniff_container(data: &[u8]) -> Option<&'static str> {
    if data.get(4..8) == Some(b"ftyp") {
        return Some(
            if data
                .get(8..12)
                .is_some_and(|b| b.eq_ignore_ascii_case(b"m4a ") || b.eq_ignore_ascii_case(b"m4b "))
            {
                "m4a"
            } else {
                "mp4"
            },
        );
    }
    if data.starts_with(b"OggS") {
        return Some("ogg");
    }
    if data.starts_with(b"fLaC") {
        return Some("flac");
    }
    if data.starts_with(b"ID3") {
        return Some("mp3");
    }
    if data.starts_with(b"RIFF") && data.get(8..12) == Some(b"WAVE") {
        return Some("wav");
    }
    if data.len() >= 2 && data[0] == 255 && data[1] & 0xe0 == 0xe0 {
        return Some(if data[1] & 0xf6 == 0xf0 { "aac" } else { "mp3" });
    }
    data.starts_with(b"\x1a\x45\xdf\xa3").then_some("webm")
}
pub fn sniff_audio_ext(data: &[u8], fallback: &str) -> String {
    match sniff_container(data) {
        Some("mp4") => ".m4a".into(),
        Some(name) => format!(".{name}"),
        None if fallback.starts_with('.') => fallback.into(),
        None => format!(".{fallback}"),
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn signatures() {
        for (data, kind) in [
            (b"....ftypM4B ".as_slice(), "m4a"),
            (b"....ftyp", "mp4"),
            (b"OggS", "ogg"),
            (b"fLaC", "flac"),
            (b"RIFF....WAVE", "wav"),
            (b"ID3", "mp3"),
            (b"\xff\xf1", "aac"),
            (b"\xff\xfb", "mp3"),
            (b"\x1a\x45\xdf\xa3", "webm"),
        ] {
            assert_eq!(sniff_container(data), Some(kind));
        }
        assert_eq!(sniff_audio_ext(b"....ftyp", "ogg"), ".m4a");
        assert_eq!(sniff_audio_ext(b"RIFF", "ogg"), ".ogg");
    }
}
