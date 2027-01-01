use amateras_agent::gateway::session_images::image_size;
fn webp(tag: &[u8], payload: &[u8]) -> Vec<u8> {
    [
        b"RIFF\0\0\0\0WEBP".as_slice(),
        tag,
        &(payload.len() as u32).to_le_bytes(),
        payload,
    ]
    .concat()
}
fn jpeg(tag: u8) -> Vec<u8> {
    vec![255, 216, 255, tag, 0, 8, 8, 0, 25, 1, 4, 0]
}
fn png(w: u32, h: u32) -> Vec<u8> {
    [
        b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".as_slice(),
        &w.to_be_bytes(),
        &h.to_be_bytes(),
    ]
    .concat()
}
fn truncated(b: &[u8]) {
    for n in 0..b.len() {
        assert_eq!(image_size(&b[..n]), None, "{n}")
    }
}

mod dimensions {
    use super::*;
    #[test]
    fn gif87() {
        assert_eq!(image_size(b"GIF87a\x02\x01\x01\0"), Some((258, 1)));
    }
    #[test]
    fn gif89() {
        assert_eq!(image_size(b"GIF89a\x01\0\xff\xff"), Some((1, 65535)));
    }
    #[test]
    fn one() {
        assert_eq!(image_size(&png(1, 1)), Some((1, 1)));
    }
    #[test]
    fn tile() {
        assert_eq!(image_size(&png(512, 513)), Some((512, 513)));
    }
    #[test]
    fn max() {
        assert_eq!(
            image_size(&png(u32::MAX, u32::MAX)),
            Some((4294967295, 4294967295))
        );
    }
    #[test]
    fn wide() {
        assert_eq!(image_size(&png(65792, 65539)), Some((65792, 65539)));
    }
    #[test]
    fn extended() {
        assert_eq!(
            image_size(&webp(b"VP8X", &[0, 0, 0, 0, 1, 2, 3, 4, 5, 6])),
            Some((197122, 394501))
        );
    }
    #[test]
    fn extended_min() {
        assert_eq!(image_size(&webp(b"VP8X", &[0; 10])), Some((1, 1)));
    }
    #[test]
    fn extended_max() {
        assert_eq!(
            image_size(&webp(b"VP8X", &[255; 10])),
            Some((16777216, 16777216))
        );
    }
    #[test]
    fn lossless() {
        assert_eq!(
            image_size(&webp(b"VP8L", &[47, 255, 255, 255, 255])),
            Some((16384, 16384))
        );
    }
    #[test]
    fn lossless_min() {
        assert_eq!(image_size(&webp(b"VP8L", &[47, 0, 0, 0, 0])), Some((1, 1)));
    }
    #[test]
    fn lossless_packed() {
        assert_eq!(image_size(&webp(b"VP8L", &[47, 5, 64, 0, 0])), Some((6, 2)));
    }
    #[test]
    fn lossy() {
        assert_eq!(
            image_size(&webp(b"VP8 ", &[0, 0, 0, 157, 1, 42, 1, 192, 2, 64])),
            Some((1, 2))
        );
    }
}

mod incomplete {
    use super::*;
    #[test]
    fn short_gif87() {
        truncated(b"GIF87a\x02\x01\x01\0");
    }
    #[test]
    fn short_gif89() {
        truncated(b"GIF89a\x01\0\xff\xff");
    }
    #[test]
    fn short_one() {
        truncated(&png(1, 1));
    }
    #[test]
    fn short_tile() {
        truncated(&png(512, 513));
    }
    #[test]
    fn short_max() {
        truncated(&png(u32::MAX, u32::MAX));
    }
    #[test]
    fn short_wide() {
        truncated(&png(65792, 65539));
    }
    #[test]
    fn short_extended() {
        truncated(&webp(b"VP8X", &[0, 0, 0, 0, 1, 2, 3, 4, 5, 6]));
    }
    #[test]
    fn short_extended_min() {
        truncated(&webp(b"VP8X", &[0; 10]));
    }
    #[test]
    fn short_extended_max() {
        truncated(&webp(b"VP8X", &[255; 10]));
    }
    #[test]
    fn short_lossless() {
        truncated(&webp(b"VP8L", &[47, 255, 255, 255, 255]));
    }
    #[test]
    fn short_lossless_min() {
        truncated(&webp(b"VP8L", &[47, 0, 0, 0, 0]));
    }
    #[test]
    fn short_lossless_packed() {
        truncated(&webp(b"VP8L", &[47, 5, 64, 0, 0]));
    }
    #[test]
    fn short_lossy() {
        truncated(&webp(b"VP8 ", &[0, 0, 0, 157, 1, 42, 1, 192, 2, 64]));
    }
}

mod jpeg_frames {
    use super::*;
    #[test]
    fn marker_192() {
        assert_eq!(image_size(&jpeg(192)), Some((260, 25)));
    }
    #[test]
    fn marker_193() {
        assert_eq!(image_size(&jpeg(193)), Some((260, 25)));
    }
    #[test]
    fn marker_194() {
        assert_eq!(image_size(&jpeg(194)), Some((260, 25)));
    }
    #[test]
    fn marker_195() {
        assert_eq!(image_size(&jpeg(195)), Some((260, 25)));
    }
    #[test]
    fn marker_196() {
        assert_eq!(image_size(&jpeg(196)), None);
    }
    #[test]
    fn marker_197() {
        assert_eq!(image_size(&jpeg(197)), Some((260, 25)));
    }
    #[test]
    fn marker_198() {
        assert_eq!(image_size(&jpeg(198)), Some((260, 25)));
    }
    #[test]
    fn marker_199() {
        assert_eq!(image_size(&jpeg(199)), Some((260, 25)));
    }
    #[test]
    fn marker_200() {
        assert_eq!(image_size(&jpeg(200)), None);
    }
    #[test]
    fn marker_201() {
        assert_eq!(image_size(&jpeg(201)), Some((260, 25)));
    }
    #[test]
    fn marker_202() {
        assert_eq!(image_size(&jpeg(202)), Some((260, 25)));
    }
    #[test]
    fn marker_203() {
        assert_eq!(image_size(&jpeg(203)), Some((260, 25)));
    }
    #[test]
    fn marker_204() {
        assert_eq!(image_size(&jpeg(204)), None);
    }
    #[test]
    fn marker_205() {
        assert_eq!(image_size(&jpeg(205)), Some((260, 25)));
    }
    #[test]
    fn marker_206() {
        assert_eq!(image_size(&jpeg(206)), Some((260, 25)));
    }
    #[test]
    fn marker_207() {
        assert_eq!(image_size(&jpeg(207)), Some((260, 25)));
    }
}

mod jpeg_segments {
    use super::*;
    #[test]
    fn comment() {
        let b = [&[255, 216, 255, 254, 0, 4, 2, 1], &jpeg(194)[2..]].concat();
        assert_eq!(image_size(&b), Some((260, 25)));
    }
    #[test]
    fn exif() {
        let b = [&[255, 216, 255, 225, 0, 5, 0, 255, 0], &jpeg(194)[2..]].concat();
        assert_eq!(image_size(&b), Some((260, 25)));
    }
    #[test]
    fn table() {
        let b = [&[255, 216, 255, 196, 0, 2], &jpeg(194)[2..]].concat();
        assert_eq!(image_size(&b), Some((260, 25)));
    }
    #[test]
    fn quantization() {
        let b = [&[255, 216, 255, 219, 0, 2], &jpeg(194)[2..]].concat();
        assert_eq!(image_size(&b), Some((260, 25)));
    }
    #[test]
    fn restart() {
        let b = [&[255, 216, 255, 208], &jpeg(194)[2..]].concat();
        assert_eq!(image_size(&b), Some((260, 25)));
    }
    #[test]
    fn restart_last() {
        let b = [&[255, 216, 255, 215], &jpeg(194)[2..]].concat();
        assert_eq!(image_size(&b), Some((260, 25)));
    }
    #[test]
    fn fill() {
        let b = [&[255, 216, 255, 255, 255, 216], &jpeg(194)[2..]].concat();
        assert_eq!(image_size(&b), Some((260, 25)));
    }
    #[test]
    fn temporary() {
        let b = [&[255, 216, 255, 1], &jpeg(194)[2..]].concat();
        assert_eq!(image_size(&b), Some((260, 25)));
    }
    #[test]
    fn multiple() {
        let b = [
            &[255, 216, 255, 224, 0, 2, 255, 1, 255, 221, 0, 3, 2],
            &jpeg(194)[2..],
        ]
        .concat();
        assert_eq!(image_size(&b), Some((260, 25)));
    }
    #[test]
    fn scan() {
        let b = [&[255, 216, 255, 218, 0, 2], &jpeg(194)[2..]].concat();
        assert_eq!(image_size(&b), None);
    }
    #[test]
    fn end() {
        let b = [&[255, 216, 255, 217], &jpeg(194)[2..]].concat();
        assert_eq!(image_size(&b), None);
    }
    #[test]
    fn stuffed() {
        let b = [&[255, 216, 255, 0], &jpeg(194)[2..]].concat();
        assert_eq!(image_size(&b), None);
    }
    #[test]
    fn oversize() {
        let b = [&[255, 216, 255, 224, 255, 255], &jpeg(194)[2..]].concat();
        assert_eq!(image_size(&b), None);
    }
    #[test]
    fn zero() {
        let b = [&[255, 216, 255, 224, 0, 0], &jpeg(194)[2..]].concat();
        assert_eq!(image_size(&b), None);
    }
    #[test]
    fn one() {
        let b = [&[255, 216, 255, 224, 0, 1], &jpeg(194)[2..]].concat();
        assert_eq!(image_size(&b), None);
    }
    #[test]
    fn non_marker() {
        let b = [&[255, 216, 255, 1, 0], &jpeg(194)[2..]].concat();
        assert_eq!(image_size(&b), None);
    }
}

mod rejected {
    use super::*;
    #[test]
    fn png_zero_width() {
        assert_eq!(image_size(&png(0, 1)), None);
    }
    #[test]
    fn png_zero_height() {
        assert_eq!(image_size(&png(1, 0)), None);
    }
    #[test]
    fn gif_zero_width() {
        assert_eq!(image_size(b"GIF89a\0\0\x01\0"), None);
    }
    #[test]
    fn gif_zero_height() {
        assert_eq!(image_size(b"GIF87a\x01\0\0\0"), None);
    }
    #[test]
    fn gif_version() {
        assert_eq!(image_size(b"GIF90a\x01\0\x01\0"), None);
    }
    #[test]
    fn bad_chunk() {
        assert_eq!(image_size(b"\x89PNG\r\n\x1a\n\0\0\0\rIDAT12345678"), None);
    }
    #[test]
    fn bad_length() {
        assert_eq!(image_size(b"\x89PNG\r\n\x1a\n\0\0\0\x0cIHDR12345678"), None);
    }
    #[test]
    fn unknown_webp() {
        assert_eq!(image_size(&webp(b"ALPH", &[1; 12])), None);
    }
    #[test]
    fn wrong_lossless() {
        assert_eq!(image_size(&webp(b"VP8L", &[0; 5])), None);
    }
    #[test]
    fn wrong_lossy() {
        assert_eq!(image_size(&webp(b"VP8 ", &[1; 10])), None);
    }
    #[test]
    fn zero_lossy() {
        assert_eq!(
            image_size(&webp(b"VP8 ", &[0, 0, 0, 157, 1, 42, 0, 0, 1, 0])),
            None
        );
    }
    #[test]
    fn short_frame() {
        assert_eq!(image_size(&[255, 216, 255, 192, 0, 6, 8, 0, 1, 0, 2]), None);
    }
    #[test]
    fn missing_marker() {
        assert_eq!(image_size(&[255, 216, 255]), None);
    }
    #[test]
    fn junk() {
        assert_eq!(image_size(b"text"), None);
    }
    #[test]
    fn empty() {
        assert_eq!(image_size(b""), None);
    }
}
