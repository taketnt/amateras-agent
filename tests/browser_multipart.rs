use amateras_agent::hermes_cli::web_upload_limit::*;
const TYPE: &str = "multipart/form-data; boundary=boundary";
const FIELD: &str = "Content-Disposition: form-data; name=\"file\"; filename=\"a.bin\"";
fn body(headers: &str, data: &[u8]) -> Vec<u8> {
    let mut raw = format!("--boundary\r\n{headers}\r\n\r\n").into_bytes();
    raw.extend_from_slice(data);
    raw.extend_from_slice(b"\r\n--boundary--\r\n");
    raw
}
fn read(headers: &str) -> Result<(String, String), u16> {
    let b = body(headers, b"abc");
    let f = browser_file(TYPE, &b, 3)?;
    Ok((f.filename, f.mime.into()))
}
fn check(t: &str) -> Result<(), u16> {
    browser_file(t, &body(FIELD, b"abc"), 3).map(|_| ())
}

mod boundary {
    use super::*;
    #[test]
    fn absent() {
        assert_eq!(check(""), Err(415))
    }
    #[test]
    fn unrelated() {
        assert_eq!(check("text/plain"), Err(415))
    }
    #[test]
    fn urlencoded() {
        assert_eq!(check("application/x-www-form-urlencoded"), Err(415))
    }
    #[test]
    fn json() {
        assert_eq!(check("application/json"), Err(415))
    }
    #[test]
    fn near() {
        assert_eq!(check("multipart/form-data2"), Err(415))
    }
    #[test]
    fn mixed() {
        assert_eq!(check("multipart/mixed"), Err(415))
    }
    #[test]
    fn missing() {
        assert_eq!(check("multipart/form-data"), Err(400))
    }
    #[test]
    fn empty() {
        assert_eq!(check("multipart/form-data;boundary="), Err(400))
    }
    #[test]
    fn quoted_empty() {
        assert_eq!(check("multipart/form-data;boundary=\"\""), Err(400))
    }
    #[test]
    fn other() {
        assert_eq!(check("multipart/form-data;foo=boundary"), Err(400))
    }
    #[test]
    fn mismatch() {
        assert_eq!(check("multipart/form-data;boundary=test"), Err(400))
    }
    #[test]
    fn spaces() {
        assert_eq!(check("multipart/form-data;boundary=bound ary"), Err(400))
    }
    #[test]
    fn end_space() {
        assert_eq!(
            check("multipart/form-data;boundary=\"boundary \""),
            Err(400)
        )
    }
    #[test]
    fn duplicate() {
        assert_eq!(
            check("multipart/form-data;boundary=boundary;Boundary=boundary"),
            Err(400)
        )
    }
    #[test]
    fn quote() {
        assert_eq!(check("multipart/form-data;boundary=\"boundary"), Err(400))
    }
    #[test]
    fn extra() {
        assert_eq!(
            check("multipart/form-data;boundary=\"boundary\"tail"),
            Err(400)
        )
    }
    #[test]
    fn missing_key() {
        assert_eq!(check("multipart/form-data;=boundary"), Err(400))
    }
    #[test]
    fn no_equals() {
        assert_eq!(check("multipart/form-data;boundary"), Err(400))
    }
    #[test]
    fn bad_key() {
        assert_eq!(check("multipart/form-data;bound ary=boundary"), Err(400))
    }
    #[test]
    fn unicode() {
        assert_eq!(check("multipart/form-data;boundary=日本"), Err(400))
    }
    #[test]
    fn at() {
        assert_eq!(check("multipart/form-data;boundary=a@b"), Err(400))
    }
    #[test]
    fn cr() {
        assert_eq!(check("multipart/form-data;boundary=ab\r"), Err(400))
    }
    #[test]
    fn lf() {
        assert_eq!(check("multipart/form-data;boundary=ab\n"), Err(400))
    }
    #[test]
    fn long() {
        assert_eq!(check("multipart/form-data;boundary=aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"),Err(400))
    }
    #[test]
    fn semicolon() {
        assert_eq!(check("multipart/form-data;boundary=\"a;b\""), Err(400))
    }
    #[test]
    fn double() {
        assert_eq!(check("multipart/form-data;;boundary=boundary"), Err(400))
    }
    #[test]
    fn ordinary() {
        assert_eq!(check("multipart/form-data; boundary=boundary"), Ok(()))
    }
    #[test]
    fn upper() {
        assert_eq!(check("MULTIPART/FORM-DATA; BOUNDARY=boundary"), Ok(()))
    }
    #[test]
    fn quoted() {
        assert_eq!(check("multipart/form-data;boundary=\"boundary\""), Ok(()))
    }
    #[test]
    fn trailing() {
        assert_eq!(check("multipart/form-data;boundary=boundary;"), Ok(()))
    }
    #[test]
    fn extra_param() {
        assert_eq!(
            check("multipart/form-data; charset=utf-8; boundary=boundary"),
            Ok(())
        )
    }
    #[test]
    fn spaced() {
        assert_eq!(check(" multipart/form-data ; boundary = boundary "), Ok(()))
    }
    #[test]
    fn over() {
        assert_eq!(check(&"x".repeat(8193)), Err(413))
    }
    #[test]
    fn max() {
        let b = "a".repeat(70);
        let raw = format!("--{b}\r\n{FIELD}\r\n\r\nabc\r\n--{b}--");
        assert!(browser_file(
            &format!("multipart/form-data;boundary={b}"),
            raw.as_bytes(),
            3
        )
        .is_ok())
    }
}

mod fields {
    use super::*;
    #[test]
    fn blank() {
        assert_eq!(read(""), Err(400))
    }
    #[test]
    fn absent() {
        assert_eq!(read("Content-Type: image/png"), Err(400))
    }
    #[test]
    fn invalid_header() {
        assert_eq!(read("-"), Err(400))
    }
    #[test]
    fn no_name() {
        assert_eq!(read(":a"), Err(400))
    }
    #[test]
    fn empty_key() {
        assert_eq!(read(" : value"), Err(400))
    }
    #[test]
    fn no_colon() {
        assert_eq!(read("Content-Disposition"), Err(400))
    }
    #[test]
    fn not_form() {
        assert_eq!(
            read("Content-Disposition: inline; name=file; filename=a"),
            Err(400)
        )
    }
    #[test]
    fn no_filename() {
        assert_eq!(read("Content-Disposition: form-data; name=file"), Err(400))
    }
    #[test]
    fn name_only() {
        assert_eq!(read("Content-Disposition: form-data; filename=a"), Err(400))
    }
    #[test]
    fn wrong_field() {
        assert_eq!(
            read("Content-Disposition: form-data; name=\"files\"; filename=\"a.bin\""),
            Err(400)
        )
    }
    #[test]
    fn case() {
        assert_eq!(
            read("Content-Disposition: form-data; name=\"File\"; filename=\"a.bin\""),
            Err(400)
        )
    }
    #[test]
    fn repeated() {
        assert_eq!(
            read("Content-Disposition: form-data; name=\"file\"; filename=\"a.bin\"; NAME=file"),
            Err(400)
        )
    }
    #[test]
    fn repeat_filename() {
        assert_eq!(
            read("Content-Disposition: form-data; name=\"file\"; filename=\"a.bin\"; FILENAME=b"),
            Err(400)
        )
    }
    #[test]
    fn bad_escape() {
        assert_eq!(
            read("Content-Disposition: form-data; name=\"file\"; filename=\"a.bin\\"),
            Err(400)
        )
    }
    #[test]
    fn not_closed() {
        assert_eq!(
            read("Content-Disposition: form-data; name=\"file\"; filename=\"a.bin"),
            Err(400)
        )
    }
    #[test]
    fn quoted_trailing() {
        assert_eq!(
            read("Content-Disposition: form-data; name=\"file\"; filename=\"a.bin\"tail"),
            Err(400)
        )
    }
    #[test]
    fn control() {
        assert_eq!(
            read("Content-Disposition: form-data; name=\"file\"; filename=\"a\nb\""),
            Err(400)
        )
    }
    #[test]
    fn duplicate() {
        assert_eq!(read("Content-Disposition: form-data; name=\"file\"; filename=\"a.bin\"\r\nContent-Disposition: form-data; name=\"file\"; filename=\"a.bin\""),Err(400))
    }
    #[test]
    fn transfer() {
        assert_eq!(read("Content-Disposition: form-data; name=\"file\"; filename=\"a.bin\"\r\nContent-Transfer-Encoding: base64"),Err(400))
    }
    #[test]
    fn two_types() {
        assert_eq!(read("Content-Disposition: form-data; name=\"file\"; filename=\"a.bin\"\r\nContent-Type: image/png\r\ncontent-type: image/png"),Err(400))
    }
    #[test]
    fn wrapped() {
        assert_eq!(read("Content-Disposition: form-data; name=\"file\"; filename=\"a.bin\"\r\n Content-Type: audio/wav"),Err(400))
    }
    #[test]
    fn lf() {
        assert_eq!(read("Content-Disposition: form-data; name=\"file\"; filename=\"a.bin\"\nContent-Type: text/plain"),Err(400))
    }
    #[test]
    fn star_only() {
        assert_eq!(
            read("Content-Disposition: form-data; name=\"file\"; filename*=\"a.bin\""),
            Err(400)
        )
    }
    #[test]
    fn quoted() {
        assert_eq!(
            read("Content-Disposition: form-data; name=\"file\"; filename=\"a.bin\"")
                .unwrap()
                .0,
            "a.bin"
        )
    }
    #[test]
    fn simple() {
        assert_eq!(
            read("Content-Disposition: form-data; name=file; filename=foo.txt")
                .unwrap()
                .0,
            "foo.txt"
        )
    }
    #[test]
    fn unicode() {
        assert_eq!(
            read("Content-Disposition: form-data; name=\"file\"; filename=\"画像.jpg\"")
                .unwrap()
                .0,
            "画像.jpg"
        )
    }
    #[test]
    fn empty() {
        assert_eq!(
            read("Content-Disposition: form-data; name=\"file\"; filename=\"\"")
                .unwrap()
                .0,
            ""
        )
    }
    #[test]
    fn semicolon() {
        assert_eq!(
            read("Content-Disposition: form-data; name=\"file\"; filename=\"my;file.txt\"")
                .unwrap()
                .0,
            "my;file.txt"
        )
    }
    #[test]
    fn quotes() {
        assert_eq!(
            read("Content-Disposition: form-data; name=\"file\"; filename=\"a\\\"b\"")
                .unwrap()
                .0,
            "a\"b"
        )
    }
    #[test]
    fn windows() {
        assert_eq!(
            read("Content-Disposition: form-data; name=\"file\"; filename=\"C:\\tmp\\a.txt\"")
                .unwrap()
                .0,
            "C:\\tmp\\a.txt"
        )
    }
    #[test]
    fn space() {
        assert_eq!(
            read("Content-Disposition: form-data; name=\"file\"; filename=\"a b\"")
                .unwrap()
                .0,
            "a b"
        )
    }
    #[test]
    fn order() {
        assert_eq!(
            read("Content-Disposition: form-data; filename=b; name=file")
                .unwrap()
                .0,
            "b"
        )
    }
    #[test]
    fn mixed_keys() {
        assert_eq!(
            read("CONTENT-DISPOSITION: FORM-DATA; NAME=\"file\"; FILENAME=\"A.BIN\"")
                .unwrap()
                .0,
            "A.BIN"
        )
    }
    #[test]
    fn unknown() {
        assert_eq!(
            read(
                "Content-Disposition: form-data; name=\"file\"; filename=\"a.bin\"\r\nX-Other: ok"
            )
            .unwrap()
            .0,
            "a.bin"
        )
    }
    #[test]
    fn default_type() {
        assert_eq!(
            read("Content-Disposition: form-data; name=\"file\"; filename=\"a.bin\"")
                .unwrap()
                .1,
            "application/octet-stream"
        )
    }
    #[test]
    fn empty_type() {
        assert_eq!(read("Content-Disposition: form-data; name=\"file\"; filename=\"a.bin\"\r\nContent-Type: ").unwrap().1,"application/octet-stream")
    }
    #[test]
    fn text() {
        assert_eq!(read("Content-Disposition: form-data; name=\"file\"; filename=\"a.bin\"\r\nContent-Type: text/plain; charset=UTF-8").unwrap().1,"text/plain")
    }
    #[test]
    fn image() {
        assert_eq!(read("Content-Disposition: form-data; name=\"file\"; filename=\"a.bin\"\r\ncontent-type: image/png").unwrap().1,"image/png")
    }
    #[test]
    fn tabs() {
        assert_eq!(read("Content-Disposition: form-data; name=\"file\"; filename=\"a.bin\"\r\nContent-Type:\taudio/wav").unwrap().1,"audio/wav")
    }
    #[test]
    fn oversized() {
        assert_eq!(
            read(&format!("{FIELD}\r\nX: {}", "x".repeat(16384))),
            Err(400)
        )
    }
}

mod content {
    use super::*;
    #[test]
    fn empty() {
        let value = "".as_bytes();
        let b = body(FIELD, value);
        assert_eq!(browser_file(TYPE, &b, value.len()).unwrap().bytes, value)
    }
    #[test]
    fn ordinary() {
        let value = "a".as_bytes();
        let b = body(FIELD, value);
        assert_eq!(browser_file(TYPE, &b, value.len()).unwrap().bytes, value)
    }
    #[test]
    fn nul() {
        let value = "\0".as_bytes();
        let b = body(FIELD, value);
        assert_eq!(browser_file(TYPE, &b, value.len()).unwrap().bytes, value)
    }
    #[test]
    fn lines() {
        let value = "a\r\nb\r\n".as_bytes();
        let b = body(FIELD, value);
        assert_eq!(browser_file(TYPE, &b, value.len()).unwrap().bytes, value)
    }
    #[test]
    fn end() {
        let value = "abc\r\n".as_bytes();
        let b = body(FIELD, value);
        assert_eq!(browser_file(TYPE, &b, value.len()).unwrap().bytes, value)
    }
    #[test]
    fn lf() {
        let value = "\n".as_bytes();
        let b = body(FIELD, value);
        assert_eq!(browser_file(TYPE, &b, value.len()).unwrap().bytes, value)
    }
    #[test]
    fn cr() {
        let value = "\r".as_bytes();
        let b = body(FIELD, value);
        assert_eq!(browser_file(TYPE, &b, value.len()).unwrap().bytes, value)
    }
    #[test]
    fn prefix() {
        let value = "--boundary".as_bytes();
        let b = body(FIELD, value);
        assert_eq!(browser_file(TYPE, &b, value.len()).unwrap().bytes, value)
    }
    #[test]
    fn near() {
        let value = "a\r\n--boundaryX".as_bytes();
        let b = body(FIELD, value);
        assert_eq!(browser_file(TYPE, &b, value.len()).unwrap().bytes, value)
    }
    #[test]
    fn partial() {
        let value = "a\r\n--bound".as_bytes();
        let b = body(FIELD, value);
        assert_eq!(browser_file(TYPE, &b, value.len()).unwrap().bytes, value)
    }
    #[test]
    fn binary() {
        let value = "\x01\x02\x7f".as_bytes();
        let b = body(FIELD, value);
        assert_eq!(browser_file(TYPE, &b, value.len()).unwrap().bytes, value)
    }
    #[test]
    fn dashes() {
        let value = "-----".as_bytes();
        let b = body(FIELD, value);
        assert_eq!(browser_file(TYPE, &b, value.len()).unwrap().bytes, value)
    }
    #[test]
    fn headers() {
        let value = "Content-Disposition: form-data; name=\"file\"; filename=\"a.bin\"".as_bytes();
        let b = body(FIELD, value);
        assert_eq!(browser_file(TYPE, &b, value.len()).unwrap().bytes, value)
    }
    #[test]
    fn multiple() {
        let b=body(FIELD,"a\r\n--boundary\r\nContent-Disposition: form-data; name=\"file\"; filename=\"a.bin\"\r\n\r\nb".as_bytes());
        assert_eq!(browser_file(TYPE, &b, 1000), Err(400))
    }
    #[test]
    fn extra() {
        let b = body(FIELD, "abc\r\n--boundary--\r\nignored".as_bytes());
        assert_eq!(browser_file(TYPE, &b, 1000), Err(400))
    }
    #[test]
    fn field() {
        let b = body(FIELD, "a\r\n--boundary\r\nname=x".as_bytes());
        assert_eq!(browser_file(TYPE, &b, 1000), Err(400))
    }
    #[test]
    fn truncated() {
        let b = body(FIELD, "a\r\n--boundary".as_bytes());
        assert_eq!(browser_file(TYPE, &b, 1000), Err(400))
    }
    #[test]
    fn no_trailer() {
        let mut b = body(FIELD, b"abc");
        b.truncate(b.len() - 2);
        assert_eq!(browser_file(TYPE, &b, 3).unwrap().bytes, b"abc")
    }
    #[test]
    fn malformed() {
        let mut b = body(FIELD, b"abc");
        b.pop();
        assert_eq!(browser_file(TYPE, &b, 3), Err(400))
    }
    #[test]
    fn preamble() {
        let mut b = body(FIELD, b"abc");
        b.insert(0, 0);
        assert_eq!(browser_file(TYPE, &b, 3), Err(400))
    }
    #[test]
    fn epilogue() {
        let mut b = body(FIELD, b"abc");
        b.push(1);
        assert_eq!(browser_file(TYPE, &b, 3), Err(400))
    }
    #[test]
    fn small() {
        assert_eq!(browser_file(TYPE, &body(FIELD, b"abc"), 2), Err(413))
    }
    #[test]
    fn framing() {
        assert_eq!(browser_file(TYPE, &vec![0; 65537], 0), Err(413))
    }
    #[test]
    fn binary_all() {
        let bytes = (0..=255).collect::<Vec<u8>>();
        let b = body(FIELD, &bytes);
        assert_eq!(browser_file(TYPE, &b, 256).unwrap().bytes, bytes)
    }
    #[test]
    fn bad_utf8() {
        let mut b = body(FIELD, b"a");
        b[17] = 255;
        assert_eq!(browser_file(TYPE, &b, 1), Err(400))
    }
}
