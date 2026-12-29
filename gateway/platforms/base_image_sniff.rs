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

#[cfg(test)]
mod tests {
    use super::looks_like_image;

    #[test]
    fn magic_needs_four_bytes_and_the_complete_signature() {
        for image in [
            &b"\x89PNG\r\n\x1a\n"[..],
            b"\xff\xd8\xff\0",
            b"GIF87a",
            b"GIF89a",
            b"BM\0\0",
            b"RIFFabcdWEBP",
        ] {
            assert!(looks_like_image(image));
            for cut in 0..image.len() {
                assert!(!looks_like_image(&image[..cut]), "cut {cut}");
            }
        }
        for other in [&b"RIFFabcdWAVE"[..], b"GIF88a", b"<svg/>", b"II*\0", b"BM"] {
            assert!(!looks_like_image(other));
        }
    }

    #[test]
    fn still_image_brands_require_a_complete_ftyp_box() {
        let mut data = *b"\0\0\0\x10ftypheic\0\0\0\0";
        for brand in [
            b"avif", b"avis", b"heic", b"heix", b"hevc", b"hevx", b"mif1", b"msf1", b"heim",
            b"heis",
        ] {
            data[8..12].copy_from_slice(brand);
            assert!(looks_like_image(&data));
            for cut in 0..data.len() {
                assert!(!looks_like_image(&data[..cut]));
            }
        }
        for size in [0u32, 1, 12, 15, 17, u32::MAX] {
            data[..4].copy_from_slice(&size.to_be_bytes());
            assert!(!looks_like_image(&data));
        }
        assert!(!looks_like_image(b"\0\0\0\x10ftypisomheic"));
        assert!(!looks_like_image(b"\0\0\0\x10freeavif\0\0\0\0"));
        assert!(looks_like_image(b"\0\0\0\x10ftypavif\0\0\0\0payload"));
    }
}
