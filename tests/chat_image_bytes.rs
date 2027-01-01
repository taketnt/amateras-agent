use amateras_agent::hermes_cli::{
    web_routers::chat_image_decode::*, web_upload_limit::CHAT_IMAGE_MAX_BYTES,
};
fn bm(w: i32, h: i32, bits: u16, pixels: &[u8]) -> Vec<u8> {
    let mut b = vec![0; 54];
    b[..2].copy_from_slice(b"BM");
    b[10] = 54;
    b[14] = 40;
    b[18..22].copy_from_slice(&w.to_le_bytes());
    b[22..26].copy_from_slice(&h.to_le_bytes());
    b[26] = 1;
    b[28..30].copy_from_slice(&bits.to_le_bytes());
    b.extend_from_slice(pixels);
    b
}
fn rgb() -> Vec<u8> {
    bm(1, 1, 24, &[3, 2, 1, 0])
}
fn box_bytes(major: &str, extra: &str) -> Vec<u8> {
    let mut buf = ((16 + extra.len()) as u32).to_be_bytes().to_vec();
    buf.extend_from_slice(b"ftyp");
    buf.extend_from_slice(major.as_bytes());
    buf.extend_from_slice(&[0; 4]);
    buf.extend_from_slice(extra.as_bytes());
    buf
}
fn error(b: &[u8], m: &str) -> u16 {
    check_image(b, m, &()).err().unwrap()
}

mod urls {
    use super::*;
    #[test]
    fn plain() {
        assert_eq!(decode_base64("YQ==", 1), Ok(vec![97]))
    }
    #[test]
    fn two() {
        assert_eq!(decode_base64("QUI=", 2), Ok(vec![65, 66]))
    }
    #[test]
    fn triple() {
        assert_eq!(decode_base64("YWJj", 3), Ok(vec![97, 98, 99]))
    }
    #[test]
    fn long() {
        assert_eq!(decode_base64("YWJjZA==", 4), Ok(vec![97, 98, 99, 100]))
    }
    #[test]
    fn empty() {
        assert_eq!(decode_base64("", 0), Ok(vec![]))
    }
    #[test]
    fn zero() {
        assert_eq!(decode_base64("AAAA", 3), Ok(vec![0, 0, 0]))
    }
    #[test]
    fn symbols() {
        assert_eq!(decode_base64("+///", 3), Ok(vec![251, 255, 255]))
    }
    #[test]
    fn unicode() {
        assert_eq!(decode_base64("5pel", 3), Ok(vec![230, 151, 165]))
    }
    #[test]
    fn no_data() {
        assert_eq!(decode_data_url("YQ==", 20), Err(400))
    }
    #[test]
    fn url() {
        assert_eq!(decode_data_url("https://a", 20), Err(400))
    }
    #[test]
    fn missing_comma() {
        assert_eq!(decode_data_url("data:;base64", 20), Err(400))
    }
    #[test]
    fn percent() {
        assert_eq!(decode_data_url("data:text/plain,abc", 20), Err(400))
    }
    #[test]
    fn fake() {
        assert_eq!(
            decode_data_url("data:image/png;base64jpeg,YQ==", 20),
            Err(400)
        )
    }
    #[test]
    fn bad_char() {
        assert_eq!(decode_data_url("data:;base64,*AAA", 20), Err(400))
    }
    #[test]
    fn pad() {
        assert_eq!(decode_data_url("data:;base64,A===", 20), Err(400))
    }
    #[test]
    fn interior() {
        assert_eq!(decode_data_url("data:;base64,YQ==YQ==", 20), Err(400))
    }
    #[test]
    fn unpad() {
        assert_eq!(decode_data_url("data:;base64,YQ", 20), Err(400))
    }
    #[test]
    fn space() {
        assert_eq!(decode_data_url("data:;base64,Y Q=", 20), Err(400))
    }
    #[test]
    fn bad_mime() {
        assert_eq!(decode_data_url("data:image/ png;base64,YQ==", 20), Err(400))
    }
    #[test]
    fn upper() {
        assert_eq!(decode_data_url("DATA:;BASE64,YQ==", 20), Err(400))
    }
    #[test]
    fn urlsafe() {
        assert_eq!(decode_data_url("data:;base64,___-", 20), Err(400))
    }
    #[test]
    fn allpad() {
        assert_eq!(decode_data_url("data:;base64,====", 20), Err(400))
    }
    #[test]
    fn comma() {
        assert_eq!(decode_data_url("data:;base64,YQ==,", 20), Err(400))
    }
    #[test]
    fn zero_cap() {
        assert_eq!(decode_base64("YQ==", 0), Err(413))
    }
    #[test]
    fn over() {
        assert_eq!(decode_base64("YWJj", 2), Err(413))
    }
    #[test]
    fn over_text() {
        assert_eq!(decode_base64("YWJjZA==", 3), Err(413))
    }
    #[test]
    fn mime() {
        assert_eq!(
            decode_data_url(" data:image/png;charset=x;base64,YQ== ", 1),
            Ok((vec![97], "image/png"))
        )
    }
    #[test]
    fn generic() {
        assert_eq!(
            decode_data_url("data:;base64,", 1),
            Ok((vec![], "application/octet-stream"))
        )
    }
}

mod brands {
    use super::*;
    #[test]
    fn heic() {
        assert_eq!(container(&box_bytes("heic", "")), Some(Container::Heic))
    }
    #[test]
    fn heix() {
        assert_eq!(container(&box_bytes("heix", "")), Some(Container::Heic))
    }
    #[test]
    fn heim() {
        assert_eq!(container(&box_bytes("heim", "")), Some(Container::Heic))
    }
    #[test]
    fn heis() {
        assert_eq!(container(&box_bytes("heis", "")), Some(Container::Heic))
    }
    #[test]
    fn hevc() {
        assert_eq!(container(&box_bytes("hevc", "")), Some(Container::Heic))
    }
    #[test]
    fn hevx() {
        assert_eq!(container(&box_bytes("hevx", "")), Some(Container::Heic))
    }
    #[test]
    fn mif1() {
        assert_eq!(container(&box_bytes("mif1", "")), Some(Container::Heic))
    }
    #[test]
    fn msf1() {
        assert_eq!(container(&box_bytes("msf1", "")), Some(Container::Heic))
    }
    #[test]
    fn avif() {
        assert_eq!(container(&box_bytes("avif", "")), Some(Container::Avif))
    }
    #[test]
    fn avis() {
        assert_eq!(container(&box_bytes("avis", "")), Some(Container::Avif))
    }
    #[test]
    fn av01() {
        assert_eq!(container(&box_bytes("av01", "")), Some(Container::Avif))
    }
    #[test]
    fn av1_wins() {
        assert_eq!(
            container(&box_bytes("mif1", "heicav01")),
            Some(Container::Avif)
        )
    }
    #[test]
    fn compatible() {
        assert_eq!(container(&box_bytes("isom", "hevx")), Some(Container::Heic))
    }
    #[test]
    fn unknown() {
        assert_eq!(container(&box_bytes("isom", "mp42")), None)
    }
    #[test]
    fn minor() {
        let mut b = box_bytes("isom", "");
        b[12..16].copy_from_slice(b"heic");
        assert_eq!(container(&b), None)
    }
    #[test]
    fn truncated() {
        assert_eq!(container(b"1234ftypavi"), None)
    }
    #[test]
    fn wrong() {
        assert_eq!(container(b"1234moovheic"), None)
    }
    #[test]
    fn too_small() {
        let mut b = box_bytes("isom", "avif");
        b[3] = 8;
        assert_eq!(container(&b), None)
    }
    #[test]
    fn window() {
        assert_eq!(
            container(&box_bytes("isom", &format!("{}avif", "x".repeat(48)))),
            None
        )
    }
    #[test]
    fn bad_len() {
        let mut b = box_bytes("isom", "avis");
        b[0] = 255;
        assert_eq!(container(&b), Some(Container::Avif))
    }
}

mod sizes {
    use super::*;
    #[test]
    fn zero() {
        assert_eq!(dimensions(0, 1), Err(400))
    }
    #[test]
    fn zero_h() {
        assert_eq!(dimensions(1, 0), Err(400))
    }
    #[test]
    fn one() {
        assert_eq!(dimensions(1, 1), Ok((1, 1)))
    }
    #[test]
    fn square() {
        assert_eq!(dimensions(2000, 2000), Ok((2000, 2000)))
    }
    #[test]
    fn small() {
        assert_eq!(dimensions(4000, 1000), Ok((4000, 1000)))
    }
    #[test]
    fn wide() {
        assert_eq!(dimensions(4096, 2048), Ok((2048, 1024)))
    }
    #[test]
    fn portrait() {
        assert_eq!(dimensions(3000, 6000), Ok((1024, 2048)))
    }
    #[test]
    fn edge() {
        assert_eq!(dimensions(2048, 2048), Ok((2048, 2048)))
    }
    #[test]
    fn max() {
        assert_eq!(dimensions(10000, 10000), Ok((2048, 2048)))
    }
    #[test]
    fn thin() {
        assert_eq!(dimensions(5000000, 1), Ok((2048, 1)))
    }
    #[test]
    fn over() {
        assert_eq!(dimensions(10000, 10001), Err(413))
    }
    #[test]
    fn overflow() {
        assert_eq!(dimensions(usize::MAX, 2), Err(413))
    }
}

mod bitmap {
    use super::*;
    #[test]
    fn wrong() {
        let mut b = rgb();
        b[0] = 0;
        assert_eq!(bmp_to_png(&b), Err(400))
    }
    #[test]
    fn offset() {
        let mut b = rgb();
        b[10] = 53;
        assert_eq!(bmp_to_png(&b), Err(400))
    }
    #[test]
    fn past() {
        let mut b = rgb();
        b[10] = 60;
        assert_eq!(bmp_to_png(&b), Err(400))
    }
    #[test]
    fn dib() {
        let mut b = rgb();
        b[14] = 39;
        assert_eq!(bmp_to_png(&b), Err(400))
    }
    #[test]
    fn extended() {
        let mut b = rgb();
        b[14] = 56;
        assert_eq!(bmp_to_png(&b), Err(400))
    }
    #[test]
    fn planes() {
        let mut b = rgb();
        b[26] = 2;
        assert_eq!(bmp_to_png(&b), Err(400))
    }
    #[test]
    fn bits() {
        let mut b = rgb();
        b[28] = 16;
        assert_eq!(bmp_to_png(&b), Err(400))
    }
    #[test]
    fn compressed() {
        let mut b = rgb();
        b[30] = 1;
        assert_eq!(bmp_to_png(&b), Err(400))
    }
    #[test]
    fn width() {
        let mut b = rgb();
        b[18] = 0;
        assert_eq!(bmp_to_png(&b), Err(400))
    }
    #[test]
    fn height() {
        let mut b = rgb();
        b[22] = 0;
        assert_eq!(bmp_to_png(&b), Err(400))
    }
    #[test]
    fn short() {
        assert_eq!(bmp_to_png(b"BM"), Err(400))
    }
    #[test]
    fn no_pixels() {
        assert_eq!(bmp_to_png(&bm(2, 1, 24, &[])), Err(400))
    }
    #[test]
    fn short_padding() {
        assert_eq!(bmp_to_png(&bm(1, 1, 24, &[1, 2, 3])), Err(400))
    }
    #[test]
    fn negative() {
        assert_eq!(bmp_to_png(&bm(-1, 1, 24, &[])), Err(400))
    }
    #[test]
    fn huge() {
        assert_eq!(bmp_to_png(&bm(i32::MAX, i32::MIN, 24, &[])), Err(413))
    }
    #[test]
    fn too_many_rows() {
        assert_eq!(bmp_to_png(&bm(1, i32::MIN, 24, &[])), Err(413))
    }
    #[test]
    fn signature() {
        let p = bmp_to_png(&rgb()).unwrap();
        assert_eq!(extension(&p), Some(".png"));
        assert_eq!(&p[12..16], b"IHDR");
        assert_eq!(&p[16..24], &[0, 0, 0, 1, 0, 0, 0, 1]);
        assert_eq!(&p[24..29], &[8, 2, 0, 0, 0])
    }
    #[test]
    fn red_green_blue() {
        let p = bmp_to_png(&rgb()).unwrap();
        assert_eq!(&p[48..52], &[0, 1, 2, 3])
    }
    #[test]
    fn checksum() {
        let p = bmp_to_png(&rgb()).unwrap();
        assert_eq!(&p[52..56], &[0, 14, 0, 7]);
        assert_eq!(&p[29..33], &[144, 119, 83, 222]);
        assert!(p.ends_with(&[174, 66, 96, 130]))
    }
    #[test]
    fn alpha() {
        assert_eq!(
            bmp_to_png(&bm(1, 1, 32, &[3, 2, 1, 255])),
            bmp_to_png(&rgb())
        )
    }
    #[test]
    fn bottom_up() {
        let p = bmp_to_png(&bm(1, 2, 24, &[1, 2, 3, 0, 4, 5, 6, 0])).unwrap();
        assert_eq!(&p[48..56], &[0, 6, 5, 4, 0, 3, 2, 1])
    }
    #[test]
    fn top_down() {
        let p = bmp_to_png(&bm(1, -2, 24, &[1, 2, 3, 0, 4, 5, 6, 0])).unwrap();
        assert_eq!(&p[48..56], &[0, 3, 2, 1, 0, 6, 5, 4])
    }
    #[test]
    fn two_blocks() {
        let p = bmp_to_png(&bm(1, 16384, 24, &vec![0; 65536])).unwrap();
        assert_eq!(&p[43..48], &[0, 255, 255, 0, 0]);
        assert_eq!(&p[65583..65588], &[1, 1, 0, 254, 255])
    }
    #[test]
    fn two_columns() {
        let p = bmp_to_png(&bm(2, 1, 24, &[1, 2, 3, 4, 5, 6, 7, 8])).unwrap();
        assert_eq!(&p[48..55], &[0, 3, 2, 1, 6, 5, 4])
    }
    #[test]
    fn converted() {
        let raw = rgb();
        let img = check_image(&raw, "image/bmp", &()).unwrap();
        assert_eq!(img.ext, ".png");
        assert_eq!(img.mime, "image/png");
        assert_eq!(img.bytes.as_ref(), bmp_to_png(&raw).unwrap())
    }
}
struct Codec(usize, usize, Vec<u8>);
impl ImageCodec for Codec {
    fn size(&self, _: Container, _: &[u8]) -> Result<(usize, usize), u16> {
        Ok((self.0, self.1))
    }
    fn png(&self, _: Container, _: &[u8], size: (usize, usize)) -> Result<Vec<u8>, u16> {
        assert_eq!(size, (self.0, self.1));
        Ok(self.2.clone())
    }
}
mod images {
    use super::*;
    #[test]
    fn png() {
        let raw = b"\x89PNG\r\n\x1a\n";
        let img = check_image(raw, "IMAGE/PNG", &()).unwrap();
        assert_eq!(img.ext, ".png");
        assert_eq!(img.bytes.as_ref(), raw);
        assert!(matches!(img.bytes, std::borrow::Cow::Borrowed(_)))
    }
    #[test]
    fn jpeg() {
        let raw = b"\xff\xd8\xff";
        let img = check_image(raw, "IMAGE/PNG", &()).unwrap();
        assert_eq!(img.ext, ".jpg");
        assert_eq!(img.bytes.as_ref(), raw);
        assert!(matches!(img.bytes, std::borrow::Cow::Borrowed(_)))
    }
    #[test]
    fn gif87() {
        let raw = b"GIF87a";
        let img = check_image(raw, "IMAGE/PNG", &()).unwrap();
        assert_eq!(img.ext, ".gif");
        assert_eq!(img.bytes.as_ref(), raw);
        assert!(matches!(img.bytes, std::borrow::Cow::Borrowed(_)))
    }
    #[test]
    fn gif89() {
        let raw = b"GIF89a";
        let img = check_image(raw, "IMAGE/PNG", &()).unwrap();
        assert_eq!(img.ext, ".gif");
        assert_eq!(img.bytes.as_ref(), raw);
        assert!(matches!(img.bytes, std::borrow::Cow::Borrowed(_)))
    }
    #[test]
    fn webp() {
        let raw = b"RIFFabcdWEBP";
        let img = check_image(raw, "IMAGE/PNG", &()).unwrap();
        assert_eq!(img.ext, ".webp");
        assert_eq!(img.bytes.as_ref(), raw);
        assert!(matches!(img.bytes, std::borrow::Cow::Borrowed(_)))
    }
    #[test]
    fn text() {
        assert_eq!(error(b"abc", "image/png"), 400)
    }
    #[test]
    fn svg() {
        assert_eq!(error(b"<svg>", "image/png"), 400)
    }
    #[test]
    fn empty() {
        assert_eq!(error(b"", "image/png"), 400)
    }
    #[test]
    fn riff() {
        assert_eq!(error(b"RIFFxxxxWAVE", "image/png"), 400)
    }
    #[test]
    fn gif() {
        assert_eq!(error(b"GIF89", "image/png"), 400)
    }
    #[test]
    fn bad_bmp() {
        assert_eq!(error(b"BM", "image/png"), 400)
    }
    #[test]
    fn short_png() {
        assert_eq!(error(b"\x89PNG", "image/png"), 400)
    }
    #[test]
    fn wrong() {
        assert_eq!(error(b"GIF89a", "text/plain"), 400)
    }
    #[test]
    fn oversize() {
        assert_eq!(error(&vec![0; CHAT_IMAGE_MAX_BYTES + 1], "image/png"), 413)
    }
    #[test]
    fn no_codec() {
        assert_eq!(error(&box_bytes("heic", ""), "image/png"), 400)
    }
    #[test]
    fn heif() {
        let raw = box_bytes("heic", "");
        let codec = Codec(1, 1, bmp_to_png(&rgb()).unwrap());
        let img = check_image(&raw, "image/png", &codec).unwrap();
        assert_eq!(img.ext, ".png");
        assert_eq!(img.mime, "image/png")
    }
    #[test]
    fn avif() {
        let raw = box_bytes("avif", "");
        let codec = Codec(1, 1, bmp_to_png(&rgb()).unwrap());
        assert_eq!(
            check_image(&raw, "image/avif", &codec).unwrap().mime,
            "image/png"
        )
    }
    #[test]
    fn mismatch() {
        let raw = box_bytes("avif", "");
        let codec = Codec(2, 1, bmp_to_png(&rgb()).unwrap());
        assert_eq!(check_image(&raw, "image/avif", &codec).err(), Some(400))
    }
    #[test]
    fn not_png() {
        let raw = box_bytes("heic", "");
        assert_eq!(
            check_image(&raw, "image/heic", &Codec(1, 1, b"GIF89a".to_vec())).err(),
            Some(400)
        )
    }
    #[test]
    fn no_allocation() {
        let raw = box_bytes("heic", "");
        assert_eq!(
            check_image(&raw, "image/heic", &Codec(10001, 10000, vec![])).err(),
            Some(413)
        )
    }
}
