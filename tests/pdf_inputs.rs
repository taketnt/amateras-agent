use amateras_agent::tui_gateway::methods_prompt::*;
use serde_json::json;
use std::{fs, path::Path};
#[path = "transfer/temp.rs"]
mod temp;
use temp::Temp;
struct Unused;
impl PdfRenderer for Unused {
    fn render(&self, _: &[u8], _: PageRange) -> Result<RenderedPdf, PdfError> {
        panic!()
    }
}

mod range {
    use super::*;
    #[test]
    fn defaults() {
        let r = PageRange::parse(&json!({})).unwrap();
        assert_eq!((r.first(), r.last()), (1, 25));
    }
    #[test]
    fn both_null() {
        let r = PageRange::parse(&json!({"first_page":null,"last_page":null})).unwrap();
        assert_eq!((r.first(), r.last()), (1, 25));
    }
    #[test]
    fn first_zero() {
        let r = PageRange::parse(&json!({"first_page":0})).unwrap();
        assert_eq!((r.first(), r.last()), (1, 25));
    }
    #[test]
    fn first_null() {
        let r = PageRange::parse(&json!({"first_page":null,"last_page":3})).unwrap();
        assert_eq!((r.first(), r.last()), (1, 3));
    }
    #[test]
    fn last_null() {
        let r = PageRange::parse(&json!({"first_page":999,"last_page":null})).unwrap();
        assert_eq!((r.first(), r.last()), (999, 1023));
    }
    #[test]
    fn last_only() {
        let r = PageRange::parse(&json!({"last_page":17})).unwrap();
        assert_eq!((r.first(), r.last()), (1, 17));
    }
    #[test]
    fn first_only() {
        let r = PageRange::parse(&json!({"first_page":2})).unwrap();
        assert_eq!((r.first(), r.last()), (2, 26));
    }
    #[test]
    fn one() {
        let r = PageRange::parse(&json!({"first_page":1,"last_page":1})).unwrap();
        assert_eq!((r.first(), r.last()), (1, 1));
    }
    #[test]
    fn offset() {
        let r = PageRange::parse(&json!({"first_page":22,"last_page":29})).unwrap();
        assert_eq!((r.first(), r.last()), (22, 29));
    }
    #[test]
    fn max() {
        let r = PageRange::parse(&json!({"first_page":999,"last_page":1023})).unwrap();
        assert_eq!((r.first(), r.last()), (999, 1023));
    }
    #[test]
    fn upper() {
        let r = PageRange::parse(&json!({"first_page":2147483647})).unwrap();
        assert_eq!((r.first(), r.last()), (2147483647, 2147483647));
    }
    #[test]
    fn upper_clamp() {
        let r = PageRange::parse(&json!({"first_page":2147483640})).unwrap();
        assert_eq!((r.first(), r.last()), (2147483640, 2147483647));
    }
    #[test]
    fn exact_upper() {
        let r = PageRange::parse(&json!({"first_page":2147483623})).unwrap();
        assert_eq!((r.first(), r.last()), (2147483623, 2147483647));
    }
}

mod bad_range {
    use super::*;
    #[test]
    fn bad_object() {
        assert_eq!(PageRange::parse(&json!([])), Err(PdfError::Parameters));
    }
    #[test]
    fn null() {
        assert_eq!(PageRange::parse(&json!(null)), Err(PdfError::Parameters));
    }
    #[test]
    fn number() {
        assert_eq!(PageRange::parse(&json!(1)), Err(PdfError::Parameters));
    }
    #[test]
    fn flag() {
        assert_eq!(PageRange::parse(&json!(true)), Err(PdfError::Parameters));
    }
    #[test]
    fn string() {
        assert_eq!(PageRange::parse(&json!("1")), Err(PdfError::Parameters));
    }
    #[test]
    fn zero() {
        assert_eq!(
            PageRange::parse(&json!({"last_page":0})),
            Err(PdfError::Parameters)
        );
    }
    #[test]
    fn backwards() {
        assert_eq!(
            PageRange::parse(&json!({"first_page":7,"last_page":6})),
            Err(PdfError::Parameters)
        );
    }
    #[test]
    fn zero_both() {
        assert_eq!(
            PageRange::parse(&json!({"first_page":0,"last_page":0})),
            Err(PdfError::Parameters)
        );
    }
    #[test]
    fn first_page_negative() {
        assert_eq!(
            PageRange::parse(&json!({"first_page":-1})),
            Err(PdfError::Parameters)
        );
    }
    #[test]
    fn first_page_overflow() {
        assert_eq!(
            PageRange::parse(&json!({"first_page":2147483648u64})),
            Err(PdfError::Parameters)
        );
    }
    #[test]
    fn first_page_large() {
        assert_eq!(
            PageRange::parse(&json!({"first_page":4294967296u64})),
            Err(PdfError::Parameters)
        );
    }
    #[test]
    fn first_page_fraction() {
        assert_eq!(
            PageRange::parse(&json!({"first_page":0.5})),
            Err(PdfError::Parameters)
        );
    }
    #[test]
    fn first_page_bool() {
        assert_eq!(
            PageRange::parse(&json!({"first_page":true})),
            Err(PdfError::Parameters)
        );
    }
    #[test]
    fn first_page_other_bool() {
        assert_eq!(
            PageRange::parse(&json!({"first_page":false})),
            Err(PdfError::Parameters)
        );
    }
    #[test]
    fn first_page_empty() {
        assert_eq!(
            PageRange::parse(&json!({"first_page":""})),
            Err(PdfError::Parameters)
        );
    }
    #[test]
    fn first_page_string() {
        assert_eq!(
            PageRange::parse(&json!({"first_page":"1"})),
            Err(PdfError::Parameters)
        );
    }
    #[test]
    fn first_page_array() {
        assert_eq!(
            PageRange::parse(&json!({"first_page":[1]})),
            Err(PdfError::Parameters)
        );
    }
    #[test]
    fn first_page_object() {
        assert_eq!(
            PageRange::parse(&json!({"first_page":{}})),
            Err(PdfError::Parameters)
        );
    }
    #[test]
    fn first_page_spaces() {
        assert_eq!(
            PageRange::parse(&json!({"first_page":" 2 "})),
            Err(PdfError::Parameters)
        );
    }
    #[test]
    fn first_page_sign() {
        assert_eq!(
            PageRange::parse(&json!({"first_page":"+1"})),
            Err(PdfError::Parameters)
        );
    }
    #[test]
    fn last_page_negative() {
        assert_eq!(
            PageRange::parse(&json!({"last_page":-1})),
            Err(PdfError::Parameters)
        );
    }
    #[test]
    fn last_page_overflow() {
        assert_eq!(
            PageRange::parse(&json!({"last_page":2147483648u64})),
            Err(PdfError::Parameters)
        );
    }
    #[test]
    fn last_page_large() {
        assert_eq!(
            PageRange::parse(&json!({"last_page":4294967296u64})),
            Err(PdfError::Parameters)
        );
    }
    #[test]
    fn last_page_fraction() {
        assert_eq!(
            PageRange::parse(&json!({"last_page":0.5})),
            Err(PdfError::Parameters)
        );
    }
    #[test]
    fn last_page_bool() {
        assert_eq!(
            PageRange::parse(&json!({"last_page":true})),
            Err(PdfError::Parameters)
        );
    }
    #[test]
    fn last_page_other_bool() {
        assert_eq!(
            PageRange::parse(&json!({"last_page":false})),
            Err(PdfError::Parameters)
        );
    }
    #[test]
    fn last_page_empty() {
        assert_eq!(
            PageRange::parse(&json!({"last_page":""})),
            Err(PdfError::Parameters)
        );
    }
    #[test]
    fn last_page_string() {
        assert_eq!(
            PageRange::parse(&json!({"last_page":"1"})),
            Err(PdfError::Parameters)
        );
    }
    #[test]
    fn last_page_array() {
        assert_eq!(
            PageRange::parse(&json!({"last_page":[1]})),
            Err(PdfError::Parameters)
        );
    }
    #[test]
    fn last_page_object() {
        assert_eq!(
            PageRange::parse(&json!({"last_page":{}})),
            Err(PdfError::Parameters)
        );
    }
    #[test]
    fn last_page_spaces() {
        assert_eq!(
            PageRange::parse(&json!({"last_page":" 2 "})),
            Err(PdfError::Parameters)
        );
    }
    #[test]
    fn last_page_sign() {
        assert_eq!(
            PageRange::parse(&json!({"last_page":"+1"})),
            Err(PdfError::Parameters)
        );
    }
}

mod large_range {
    use super::*;
    #[test]
    fn too_many() {
        assert_eq!(
            PageRange::parse(&json!({"last_page":26})),
            Err(PdfError::TooMany)
        );
    }
    #[test]
    fn offset() {
        assert_eq!(
            PageRange::parse(&json!({"first_page":100,"last_page":125})),
            Err(PdfError::TooMany)
        );
    }
    #[test]
    fn all() {
        assert_eq!(
            PageRange::parse(&json!({"last_page":2147483647})),
            Err(PdfError::TooMany)
        );
    }
    #[test]
    fn near_max() {
        assert_eq!(
            PageRange::parse(&json!({"first_page":2147483622,"last_page":2147483647})),
            Err(PdfError::TooMany)
        );
    }
    #[test]
    fn zero_first() {
        assert_eq!(
            PageRange::parse(&json!({"first_page":0,"last_page":26})),
            Err(PdfError::TooMany)
        );
    }
}

mod metadata {
    use super::*;
    #[test]
    fn one() {
        assert_eq!(page_total("Pages: 1"), Some(1));
    }
    #[test]
    fn many() {
        assert_eq!(page_total("Pages:    300"), Some(300));
    }
    #[test]
    fn zeroes() {
        assert_eq!(page_total("Pages: 0004"), Some(4));
    }
    #[test]
    fn tabs() {
        assert_eq!(page_total("Pages:\t22"), Some(22));
    }
    #[test]
    fn line_end() {
        assert_eq!(page_total("Title: title\r\nPages:   7\r\n"), Some(7));
    }
    #[test]
    fn unicode() {
        assert_eq!(page_total("Title: 仕様\nPages: 2\nAuthor: 著者"), Some(2));
    }
    #[test]
    fn spaces() {
        assert_eq!(page_total("Pages: 45   "), Some(45));
    }
    #[test]
    fn missing() {
        assert_eq!(page_total(""), None);
    }
    #[test]
    fn blank() {
        assert_eq!(page_total("Pages:"), None);
    }
    #[test]
    fn case() {
        assert_eq!(page_total("pages: 4"), None);
    }
    #[test]
    fn wrong() {
        assert_eq!(page_total("Page: 3"), None);
    }
    #[test]
    fn prefix() {
        assert_eq!(page_total("Title: Pages: 8"), None);
    }
    #[test]
    fn space_before() {
        assert_eq!(page_total(" Pages: 8"), None);
    }
    #[test]
    fn negative() {
        assert_eq!(page_total("Pages: -2"), None);
    }
    #[test]
    fn plus() {
        assert_eq!(page_total("Pages: +1"), None);
    }
    #[test]
    fn zero() {
        assert_eq!(page_total("Pages: 0"), None);
    }
    #[test]
    fn overflow() {
        assert_eq!(page_total("Pages: 4294967296"), None);
    }
    #[test]
    fn numeric_text() {
        assert_eq!(page_total("Pages: 1.2"), None);
    }
    #[test]
    fn suffix() {
        assert_eq!(page_total("Pages: 3 more"), None);
    }
    #[test]
    fn localized() {
        assert_eq!(page_total("ページ数: 3"), None);
    }
    #[test]
    fn mixed() {
        assert_eq!(page_total("Pages: xyz\nPages: 7"), Some(7));
    }
    #[test]
    fn two() {
        assert_eq!(page_total("Pages: 2\nPages: 3"), Some(2));
    }
    #[test]
    fn without_space() {
        assert_eq!(page_total("Pages:44"), Some(44));
    }
    #[test]
    fn nonascii() {
        assert_eq!(page_total("Pages: ３"), None);
    }
}

mod data {
    use super::*;
    #[test]
    fn plain() {
        assert_eq!(decode_pdf("JVBERi0xLjc=").unwrap(), b"%PDF-1.7");
    }
    #[test]
    fn wrapped() {
        assert_eq!(
            decode_pdf("data:application/pdf;base64,JVBERi0xLjc=").unwrap(),
            b"%PDF-1.7"
        );
    }
    #[test]
    fn upper() {
        assert_eq!(
            decode_pdf("DATA:APPLICATION/PDF;BASE64,JVBERi0xLjc=").unwrap(),
            b"%PDF-1.7"
        );
    }
    #[test]
    fn surrounding() {
        assert_eq!(decode_pdf("  JVBERi0xLjc=  ").unwrap(), b"%PDF-1.7");
    }
    #[test]
    fn lines() {
        assert_eq!(decode_pdf("JVBE\r\nRi0xLjc=").unwrap(), b"%PDF-1.7");
    }
    #[test]
    fn tabs() {
        assert_eq!(decode_pdf("JVBE\tRi0xLjc=").unwrap(), b"%PDF-1.7");
    }
    #[test]
    fn mime_lines() {
        assert_eq!(
            decode_pdf("data:application/pdf;base64,JVBE\nRi0xLjc=").unwrap(),
            b"%PDF-1.7"
        );
    }
    #[test]
    fn split() {
        assert_eq!(decode_pdf("J V B E R i 0 x L j c =").unwrap(), b"%PDF-1.7");
    }
}

mod payload {
    use super::*;
    #[test]
    fn empty() {
        assert_eq!(decode_pdf(""), Err(PdfError::Payload));
    }
    #[test]
    fn blank() {
        assert_eq!(decode_pdf(" \n"), Err(PdfError::Payload));
    }
    #[test]
    fn short() {
        assert_eq!(decode_pdf("JVBERg=="), Err(PdfError::Payload));
    }
    #[test]
    fn jpeg() {
        assert_eq!(decode_pdf("/9j/"), Err(PdfError::Payload));
    }
    #[test]
    fn png() {
        assert_eq!(decode_pdf("iVBORw0KGgo="), Err(PdfError::Payload));
    }
    #[test]
    fn gif() {
        assert_eq!(decode_pdf("R0lGODlh"), Err(PdfError::Payload));
    }
    #[test]
    fn junk() {
        assert_eq!(decode_pdf("junk"), Err(PdfError::Payload));
    }
    #[test]
    fn unpad() {
        assert_eq!(decode_pdf("JVBERi0"), Err(PdfError::Payload));
    }
    #[test]
    fn padding() {
        assert_eq!(decode_pdf("JVBERi0==="), Err(PdfError::Payload));
    }
    #[test]
    fn wrong_separator() {
        assert_eq!(
            decode_pdf("data:application/pdf;base64;JVBERi0="),
            Err(PdfError::Payload)
        );
    }
    #[test]
    fn no_encoding() {
        assert_eq!(
            decode_pdf("data:application/pdf,JVBERi0="),
            Err(PdfError::Payload)
        );
    }
    #[test]
    fn mime() {
        assert_eq!(
            decode_pdf("data:text/plain;base64,JVBERi0="),
            Err(PdfError::Payload)
        );
    }
    #[test]
    fn image() {
        assert_eq!(
            decode_pdf("data:image/png;base64,JVBERi0="),
            Err(PdfError::Payload)
        );
    }
    #[test]
    fn parameter() {
        assert_eq!(
            decode_pdf("data:application/pdf;charset=UTF-8;base64,JVBERi0="),
            Err(PdfError::Payload)
        );
    }
    #[test]
    fn no_data() {
        assert_eq!(
            decode_pdf("data:application/pdf;base64,"),
            Err(PdfError::Payload)
        );
    }
    #[test]
    fn no_comma() {
        assert_eq!(
            decode_pdf("data:application/pdf;base64"),
            Err(PdfError::Payload)
        );
    }
    #[test]
    fn invalid() {
        assert_eq!(decode_pdf("JVBE!i0="), Err(PdfError::Payload));
    }
    #[test]
    fn prefix() {
        assert_eq!(decode_pdf("YWJjJVBERi0="), Err(PdfError::Payload));
    }
    #[test]
    fn lower() {
        assert_eq!(decode_pdf("JXBkZi0="), Err(PdfError::Payload));
    }
    #[test]
    fn empty_mime() {
        assert_eq!(decode_pdf("data:;base64,JVBERi0="), Err(PdfError::Payload));
    }
    #[test]
    fn partial() {
        assert_eq!(decode_pdf("JVBE"), Err(PdfError::Payload));
    }
    #[test]
    fn nonascii() {
        assert_eq!(decode_pdf("日本語"), Err(PdfError::Payload));
    }
    #[test]
    fn mime_suffix() {
        assert_eq!(
            decode_pdf("data:application/pdf-x;base64,JVBERi0="),
            Err(PdfError::Payload)
        );
    }
}

mod errors {
    use super::*;
    #[test]
    fn permission() {
        let e = PdfError::Permission;
        assert_eq!(e.code(), 4001);
        assert!(!e.message().is_empty());
    }
    #[test]
    fn parameters() {
        let e = PdfError::Parameters;
        assert_eq!(e.code(), 4015);
        assert!(!e.message().is_empty());
    }
    #[test]
    fn source() {
        let e = PdfError::Source;
        assert_eq!(e.code(), 4016);
        assert!(!e.message().is_empty());
    }
    #[test]
    fn payload() {
        let e = PdfError::Payload;
        assert_eq!(e.code(), 4017);
        assert!(!e.message().is_empty());
    }
    #[test]
    fn toolarge() {
        let e = PdfError::TooLarge;
        assert_eq!(e.code(), 4018);
        assert!(!e.message().is_empty());
    }
    #[test]
    fn toomany() {
        let e = PdfError::TooMany;
        assert_eq!(e.code(), 4019);
        assert!(!e.message().is_empty());
    }
    #[test]
    fn unavailable() {
        let e = PdfError::Unavailable;
        assert_eq!(e.code(), 5028);
        assert!(!e.message().is_empty());
    }
    #[test]
    fn timeout() {
        let e = PdfError::Timeout;
        assert_eq!(e.code(), 5028);
        assert!(!e.message().is_empty());
    }
    #[test]
    fn render() {
        let e = PdfError::Render;
        assert_eq!(e.code(), 5028);
        assert!(!e.message().is_empty());
    }
    #[test]
    fn storage() {
        let e = PdfError::Storage;
        assert_eq!(e.code(), 5000);
        assert!(!e.message().is_empty());
    }
}

mod files {
    use super::*;
    #[test]
    fn ascii() {
        let t = Temp::new();
        let mut p = PdfAttachments::new(Unused, None).unwrap();
        let f = t.0.join("file.pdf");
        fs::write(&f, b"%PDF-1.7").unwrap();
        assert!(p.select(&f).is_ok());
        assert!(p.forget(&f));
    }
    #[test]
    fn upper() {
        let t = Temp::new();
        let mut p = PdfAttachments::new(Unused, None).unwrap();
        let f = t.0.join("FILE.PDF");
        fs::write(&f, b"%PDF-1.7").unwrap();
        assert!(p.select(&f).is_ok());
        assert!(p.forget(&f));
    }
    #[test]
    fn mixed() {
        let t = Temp::new();
        let mut p = PdfAttachments::new(Unused, None).unwrap();
        let f = t.0.join("x.PdF");
        fs::write(&f, b"%PDF-1.7").unwrap();
        assert!(p.select(&f).is_ok());
        assert!(p.forget(&f));
    }
    #[test]
    fn unicode() {
        let t = Temp::new();
        let mut p = PdfAttachments::new(Unused, None).unwrap();
        let f = t.0.join("見積書.pdf");
        fs::write(&f, b"%PDF-1.7").unwrap();
        assert!(p.select(&f).is_ok());
        assert!(p.forget(&f));
    }
    #[test]
    fn spaces() {
        let t = Temp::new();
        let mut p = PdfAttachments::new(Unused, None).unwrap();
        let f = t.0.join("a b.pdf");
        fs::write(&f, b"%PDF-1.7").unwrap();
        assert!(p.select(&f).is_ok());
        assert!(p.forget(&f));
    }
    #[test]
    fn multiple() {
        let t = Temp::new();
        let mut p = PdfAttachments::new(Unused, None).unwrap();
        let f = t.0.join("x.exe.pdf");
        fs::write(&f, b"%PDF-1.7").unwrap();
        assert!(p.select(&f).is_ok());
        assert!(p.forget(&f));
    }
    #[test]
    fn extension_only() {
        let t = Temp::new();
        let mut p = PdfAttachments::new(Unused, None).unwrap();
        let f = t.0.join(".pdf");
        fs::write(&f, b"%PDF-1.7").unwrap();
        assert!(p.select(&f).is_err());
        assert!(!p.forget(&f));
    }
    #[test]
    fn wrong() {
        let t = Temp::new();
        let mut p = PdfAttachments::new(Unused, None).unwrap();
        let f = t.0.join("image.png");
        fs::write(&f, b"%PDF-1.7").unwrap();
        assert!(p.select(&f).is_err());
        assert!(!p.forget(&f));
    }
    #[test]
    fn no_ext() {
        let t = Temp::new();
        let mut p = PdfAttachments::new(Unused, None).unwrap();
        let f = t.0.join("document");
        fs::write(&f, b"%PDF-1.7").unwrap();
        assert!(p.select(&f).is_err());
        assert!(!p.forget(&f));
    }
    #[test]
    fn extra() {
        let t = Temp::new();
        let mut p = PdfAttachments::new(Unused, None).unwrap();
        let f = t.0.join("x.pdf.bak");
        fs::write(&f, b"%PDF-1.7").unwrap();
        assert!(p.select(&f).is_err());
        assert!(!p.forget(&f));
    }
    #[test]
    fn dot() {
        let t = Temp::new();
        let mut p = PdfAttachments::new(Unused, None).unwrap();
        let f = t.0.join("file.pdf.");
        fs::write(&f, b"%PDF-1.7").unwrap();
        assert!(p.select(&f).is_err());
        assert!(!p.forget(&f));
    }
    #[test]
    fn trailing() {
        let t = Temp::new();
        let mut p = PdfAttachments::new(Unused, None).unwrap();
        let f = t.0.join("file.pdf ");
        fs::write(&f, b"%PDF-1.7").unwrap();
        assert!(p.select(&f).is_err());
        assert!(!p.forget(&f));
    }
}

mod picker {
    use super::*;
    #[test]
    fn missing() {
        let t = Temp::new();
        let mut p = PdfAttachments::new(Unused, None).unwrap();
        let f = t.0.join("f.pdf");
        assert_eq!(p.select(&f), Err(PdfError::Source));
    }
    #[test]
    fn directory() {
        let t = Temp::new();
        let mut p = PdfAttachments::new(Unused, None).unwrap();
        let f = t.0.join("f.pdf");
        fs::create_dir(&f).unwrap();
        assert_eq!(p.select(&f), Err(PdfError::Source));
    }
    #[test]
    fn relative() {
        let t = Temp::new();
        let mut p = PdfAttachments::new(Unused, None).unwrap();
        let f = t.0.join("f.pdf");
        assert_eq!(p.select(Path::new("f.pdf")), Err(PdfError::Source));
        assert!(!p.forget(&f));
    }
    #[test]
    fn empty() {
        let t = Temp::new();
        let mut p = PdfAttachments::new(Unused, None).unwrap();
        let f = t.0.join("f.pdf");
        fs::write(&f, []).unwrap();
        assert_eq!(p.select(&f), Err(PdfError::Source));
    }
    #[test]
    fn bad_signature() {
        let t = Temp::new();
        let mut p = PdfAttachments::new(Unused, None).unwrap();
        let f = t.0.join("f.pdf");
        fs::write(&f, b"GIF89a").unwrap();
        assert_eq!(p.select(&f), Err(PdfError::Payload));
    }
    #[test]
    fn hardlink() {
        let t = Temp::new();
        let mut p = PdfAttachments::new(Unused, None).unwrap();
        let f = t.0.join("f.pdf");
        fs::write(&f, b"%PDF-").unwrap();
        fs::hard_link(&f, t.0.join("h")).unwrap();
        assert_eq!(p.select(&f), Err(PdfError::Source));
    }
    #[test]
    fn oversize() {
        let t = Temp::new();
        let mut p = PdfAttachments::new(Unused, None).unwrap();
        let f = t.0.join("f.pdf");
        fs::File::create(&f)
            .unwrap()
            .set_len(PDF_ATTACH_MAX_BYTES as u64 + 1)
            .unwrap();
        assert_eq!(p.select(&f), Err(PdfError::TooLarge));
    }
    #[test]
    fn quota() {
        let t = Temp::new();
        let mut p = PdfAttachments::new(Unused, None).unwrap();
        let f = t.0.join("f.pdf");
        fs::write(&f, b"%PDF-").unwrap();
        p.select(&f).unwrap();
        let q = t.0.join("other.pdf");
        fs::File::create(&q)
            .unwrap()
            .set_len(PDF_ATTACH_MAX_BYTES as u64)
            .unwrap();
        assert_eq!(p.select(&q), Err(PdfError::TooLarge));
    }
    #[test]
    fn replace() {
        let t = Temp::new();
        let mut p = PdfAttachments::new(Unused, None).unwrap();
        let f = t.0.join("f.pdf");
        fs::write(&f, b"%PDF-").unwrap();
        p.select(&f).unwrap();
        p.select(&f).unwrap();
        assert!(p.forget(&f));
        assert!(!p.forget(&f));
    }
    #[test]
    fn capacity() {
        let t = Temp::new();
        let mut p = PdfAttachments::new(Unused, None).unwrap();
        let f = t.0.join("f.pdf");
        for i in 0..64 {
            let v = t.0.join(format!("{i}.pdf"));
            fs::write(&v, b"%PDF-").unwrap();
            p.select(&v).unwrap();
        }
        fs::write(&f, b"%PDF-").unwrap();
        assert_eq!(p.select(&f), Err(PdfError::TooMany));
        p.select(&t.0.join("1.pdf")).unwrap();
        p.forget(&t.0.join("0.pdf"));
        p.select(&f).unwrap();
    }
}
