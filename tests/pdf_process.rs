#![cfg(unix)]
use amateras_agent::tui_gateway::methods_prompt::*;
use serde_json::json;
use std::{
    fs,
    os::unix::fs::{symlink, PermissionsExt},
    path::{Path, PathBuf},
    time::Duration,
};
#[path = "transfer/temp.rs"]
mod temp;
use temp::Temp;
fn page(index: u32) -> Vec<u8> {
    let mut bmp = vec![0u8; 58];
    bmp[..2].copy_from_slice(b"BM");
    bmp[10] = 54;
    bmp[14] = 40;
    bmp[18] = 1;
    bmp[22] = 1;
    bmp[26] = 1;
    bmp[28] = 24;
    bmp[54..58].copy_from_slice(&index.to_le_bytes());
    amateras_agent::hermes_cli::web_routers::chat_image_decode::bmp_to_png(&bmp).unwrap()
}
fn script(root: &Path, name: &str, body: &str) -> PathBuf {
    let path = root.join(name);
    fs::write(&path, format!("#!/bin/sh\nset -eu\n{body}\n")).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
    path
}
fn write_png(path: &str, bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut raw = String::new();
    for byte in bytes {
        write!(raw, "\\{byte:03o}").unwrap();
    }
    format!("printf '{raw}' > '{path}'\n")
}
fn png(path: &str) -> String {
    write_png(path, &page(1))
}
fn range(first: u32, last: u32) -> PageRange {
    PageRange::parse(&json!({"first_page":first,"last_page":last})).unwrap()
}
fn run(body: &str, info: Option<&str>, pages: PageRange) -> Result<RenderedPdf, PdfError> {
    let t = Temp::new();
    let path = script(&t.0, "pdf tool", body);
    let metadata = info.map(|text| script(&t.0, "pdf info", text));
    let work = t.0.join("scratch with spaces");
    let renderer = Poppler::new(&path, metadata.as_deref(), &work)
        .unwrap()
        .with_timeouts(Duration::from_secs(4), Duration::from_secs(2));
    let r = renderer.render(b"%PDF-1.7", pages);
    assert_eq!(fs::read_dir(work).unwrap().count(), 0);
    r
}
fn bad(body: &str) {
    assert_eq!(run(body, None, range(1, 25)).err(), Some(PdfError::Render))
}

mod process {
    use super::*;
    #[test]
    fn args() {
        let body = format!("{}\n{}", "test \"$#\" -eq 9", png("page-007.png"));
        let r = run(&body, None, range(7, 15)).unwrap();
        assert_eq!(r.pages, vec![(7, page(1))]);
    }
    #[test]
    fn format() {
        let body = format!("{}\n{}", "test \"$1\" = -png", png("page-007.png"));
        let r = run(&body, None, range(7, 15)).unwrap();
        assert_eq!(r.pages, vec![(7, page(1))]);
    }
    #[test]
    fn resolution() {
        let body = format!("{}\n{}", "test \"$2:$3\" = -r:150", png("page-007.png"));
        let r = run(&body, None, range(7, 15)).unwrap();
        assert_eq!(r.pages, vec![(7, page(1))]);
    }
    #[test]
    fn first() {
        let body = format!("{}\n{}", "test \"$4:$5\" = -f:7", png("page-007.png"));
        let r = run(&body, None, range(7, 15)).unwrap();
        assert_eq!(r.pages, vec![(7, page(1))]);
    }
    #[test]
    fn last() {
        let body = format!("{}\n{}", "test \"$6:$7\" = -l:15", png("page-007.png"));
        let r = run(&body, None, range(7, 15)).unwrap();
        assert_eq!(r.pages, vec![(7, page(1))]);
    }
    #[test]
    fn file() {
        let body = format!("{}\n{}", "test \"$8\" = input.pdf", png("page-007.png"));
        let r = run(&body, None, range(7, 15)).unwrap();
        assert_eq!(r.pages, vec![(7, page(1))]);
    }
    #[test]
    fn prefix() {
        let body = format!("{}\n{}", "test \"$9\" = page", png("page-007.png"));
        let r = run(&body, None, range(7, 15)).unwrap();
        assert_eq!(r.pages, vec![(7, page(1))]);
    }
    #[test]
    fn input() {
        let body = format!(
            "{}\n{}",
            "test \"$(/bin/cat input.pdf)\" = %PDF-1.7",
            png("page-007.png")
        );
        let r = run(&body, None, range(7, 15)).unwrap();
        assert_eq!(r.pages, vec![(7, page(1))]);
    }
    #[test]
    fn stdin() {
        let body = format!(
            "{}\n{}",
            "if read -r line; then exit 1; fi",
            png("page-007.png")
        );
        let r = run(&body, None, range(7, 15)).unwrap();
        assert_eq!(r.pages, vec![(7, page(1))]);
    }
    #[test]
    fn home() {
        let body = format!("{}\n{}", "test \"$HOME\" = \"$PWD\"", png("page-007.png"));
        let r = run(&body, None, range(7, 15)).unwrap();
        assert_eq!(r.pages, vec![(7, page(1))]);
    }
    #[test]
    fn scratch() {
        let body = format!("{}\n{}", "test \"$TMPDIR\" = \"$PWD\"", png("page-007.png"));
        let r = run(&body, None, range(7, 15)).unwrap();
        assert_eq!(r.pages, vec![(7, page(1))]);
    }
    #[test]
    fn temp() {
        let body = format!("{}\n{}", "test \"$TEMP\" = \"$PWD\"", png("page-007.png"));
        let r = run(&body, None, range(7, 15)).unwrap();
        assert_eq!(r.pages, vec![(7, page(1))]);
    }
    #[test]
    fn tmp() {
        let body = format!("{}\n{}", "test \"$TMP\" = \"$PWD\"", png("page-007.png"));
        let r = run(&body, None, range(7, 15)).unwrap();
        assert_eq!(r.pages, vec![(7, page(1))]);
    }
    #[test]
    fn cache() {
        let body = format!(
            "{}\n{}",
            "test \"$XDG_CACHE_HOME\" = \"$PWD\"",
            png("page-007.png")
        );
        let r = run(&body, None, range(7, 15)).unwrap();
        assert_eq!(r.pages, vec![(7, page(1))]);
    }
    #[test]
    fn locale() {
        let body = format!("{}\n{}", "test \"$LC_ALL\" = C", png("page-007.png"));
        let r = run(&body, None, range(7, 15)).unwrap();
        assert_eq!(r.pages, vec![(7, page(1))]);
    }
    #[test]
    fn ambient() {
        let body = format!("{}\n{}", "test -z \"${CARGO_HOME:-}\"", png("page-007.png"));
        let r = run(&body, None, range(7, 15)).unwrap();
        assert_eq!(r.pages, vec![(7, page(1))]);
    }
    #[test]
    fn workspace() {
        let body = format!(
            "{}\n{}",
            "test -z \"${AMATERAS_HOME:-}\"",
            png("page-007.png")
        );
        let r = run(&body, None, range(7, 15)).unwrap();
        assert_eq!(r.pages, vec![(7, page(1))]);
    }
    #[test]
    fn no_stdin() {
        let body = format!("{}\n{}", "test ! -t 0", png("page-007.png"));
        let r = run(&body, None, range(7, 15)).unwrap();
        assert_eq!(r.pages, vec![(7, page(1))]);
    }
    #[test]
    fn unrelated() {
        let body = format!("{}\n{}", "printf ignore > other.png", png("page-007.png"));
        let r = run(&body, None, range(7, 15)).unwrap();
        assert_eq!(r.pages, vec![(7, page(1))]);
    }
    #[test]
    fn invalid_stdout() {
        let body = format!("{}\n{}", "printf '\\377\\376'", png("page-007.png"));
        let r = run(&body, None, range(7, 15)).unwrap();
        assert_eq!(r.pages, vec![(7, page(1))]);
    }
    #[test]
    fn invalid_stderr() {
        let body = format!("{}\n{}", "printf '\\377\\376' >&2", png("page-007.png"));
        let r = run(&body, None, range(7, 15)).unwrap();
        assert_eq!(r.pages, vec![(7, page(1))]);
    }
    #[test]
    fn nested() {
        let body = format!(
            "{}\n{}",
            "/bin/mkdir nested; printf ignored > nested/page-7.png",
            png("page-007.png")
        );
        let r = run(&body, None, range(7, 15)).unwrap();
        assert_eq!(r.pages, vec![(7, page(1))]);
    }
}

mod page_names {
    use super::*;
    #[test]
    fn one() {
        let r = run(&png("page-1.png"), None, range(1, 1)).unwrap();
        assert_eq!(r.pages[0].0, 1);
    }
    #[test]
    fn padded() {
        let r = run(&png("page-001.png"), None, range(1, 1)).unwrap();
        assert_eq!(r.pages[0].0, 1);
    }
    #[test]
    fn long() {
        let r = run(&png("page-0000000001.png"), None, range(1, 1)).unwrap();
        assert_eq!(r.pages[0].0, 1);
    }
    #[test]
    fn two() {
        let r = run(&png("page-01.png"), None, range(1, 1)).unwrap();
        assert_eq!(r.pages[0].0, 1);
    }
}

mod invalid_outputs {
    use super::*;
    #[test]
    fn missing() {
        bad(&png("page.png"));
    }
    #[test]
    fn outside() {
        bad(&png("page-26.png"));
    }
    #[test]
    fn negative() {
        bad(&png("page--1.png"));
    }
    #[test]
    fn zero() {
        bad(&png("page-0.png"));
    }
    #[test]
    fn plus() {
        bad(&png("page-+1.png"));
    }
    #[test]
    fn uppercase() {
        bad(&png("page-1.PNG"));
    }
    #[test]
    fn empty() {
        bad(&png("page-.png"));
    }
    #[test]
    fn extra() {
        bad(&png("page-1.png.bak"));
    }
    #[test]
    fn wrong_suffix() {
        bad(&png("page-1.jpg"));
    }
    #[test]
    fn prefix() {
        bad(&png("img-1.png"));
    }
    #[test]
    fn spaces() {
        bad(&png("page- 1.png"));
    }
    #[test]
    fn decimal() {
        bad(&png("page-1.0.png"));
    }
    #[test]
    fn nonnumeric() {
        bad(&png("page-abc.png"));
    }
    #[test]
    fn overflow() {
        bad(&png("page-4294967296.png"));
    }
    #[test]
    fn missing_first() {
        bad(&png("page-2.png"));
    }
    #[test]
    fn embedded() {
        bad(&png("page-1-2.png"));
    }
    #[test]
    fn extra_dot() {
        bad(&png("page-1..png"));
    }
    #[test]
    fn not_ascii() {
        bad(&png("page-１.png"));
    }
}

mod failure {
    use super::*;
    #[test]
    fn no_pages() {
        bad("exit 0");
    }
    #[test]
    fn nonzero() {
        bad("exit 2");
    }
    #[test]
    fn subprocess_error() {
        bad("printf secret >&2; exit 3");
    }
    #[test]
    fn partial() {
        bad(&(png("page-1.png") + "exit 1"));
    }
    #[test]
    fn duplicate() {
        bad(&(png("page-1.png") + &png("page-01.png")));
    }
    #[test]
    fn gap() {
        bad(&(png("page-1.png") + &png("page-3.png")));
    }
    #[test]
    fn directory() {
        bad("/bin/mkdir page-1.png");
    }
    #[test]
    fn empty() {
        bad(": > page-1.png");
    }
    #[test]
    fn symlink() {
        bad(&(png("other") + "/bin/ln -s other page-1.png"));
    }
    #[test]
    fn hardlink() {
        bad(&(png("other") + "/bin/ln other page-1.png"));
    }
    #[test]
    fn pdf() {
        bad("/bin/ln input.pdf page-1.png");
    }
    #[test]
    fn bad_tail() {
        bad(&(png("page-1.png") + &png("page-2.png") + "printf junk > page-3.png"));
    }
    #[test]
    fn too_large() {
        let r = run(
            "/bin/dd if=/dev/zero of=page-1.png bs=1 seek=26214400 count=1",
            None,
            range(1, 1),
        );
        assert_eq!(r.err(), Some(PdfError::TooLarge));
    }
    #[test]
    fn below() {
        assert_eq!(
            run(&png("page-6.png"), None, range(7, 8)).err(),
            Some(PdfError::Render)
        );
    }
    #[test]
    fn above() {
        assert_eq!(
            run(&png("page-9.png"), None, range(7, 8)).err(),
            Some(PdfError::Render)
        );
    }
}

mod png {
    use super::*;
    #[test]
    fn signature() {
        let mut bytes = page(1);
        bytes[0] = 0;
        bad(&write_png("page-1.png", &bytes));
    }
    #[test]
    fn no_header() {
        let mut bytes = page(1);
        bytes[12] = 0;
        bad(&write_png("page-1.png", &bytes));
    }
    #[test]
    fn header_length() {
        let mut bytes = page(1);
        bytes[11] = 12;
        bad(&write_png("page-1.png", &bytes));
    }
    #[test]
    fn width() {
        let mut bytes = page(1);
        bytes[16..20].fill(0);
        bad(&write_png("page-1.png", &bytes));
    }
    #[test]
    fn height() {
        let mut bytes = page(1);
        bytes[20..24].fill(0);
        bad(&write_png("page-1.png", &bytes));
    }
    #[test]
    fn tail() {
        let mut bytes = page(1);
        bytes.pop();
        bad(&write_png("page-1.png", &bytes));
    }
    #[test]
    fn extra() {
        let mut bytes = page(1);
        bytes.push(0);
        bad(&write_png("page-1.png", &bytes));
    }
    #[test]
    fn short() {
        let mut bytes = page(1);
        bytes.truncate(24);
        bad(&write_png("page-1.png", &bytes));
    }
    #[test]
    fn no_data() {
        let mut bytes = page(1);
        let end = bytes.len() - 12;
        bytes.drain(33..end);
        bad(&write_png("page-1.png", &bytes));
    }
    #[test]
    fn bad_idat() {
        let mut bytes = page(1);
        bytes[37] = 0;
        bad(&write_png("page-1.png", &bytes));
    }
    #[test]
    fn duplicate() {
        let mut bytes = page(1);
        let head = bytes[8..33].to_vec();
        bytes.splice(33..33, head);
        bad(&write_png("page-1.png", &bytes));
    }
    #[test]
    fn oversized() {
        let mut bytes = page(1);
        bytes[33..37].fill(255);
        bad(&write_png("page-1.png", &bytes));
    }
    #[test]
    fn bad_end() {
        let mut bytes = page(1);
        let end = bytes.len();
        bytes[end - 1] = 0;
        bad(&write_png("page-1.png", &bytes));
    }
    #[test]
    fn truncated() {
        let mut bytes = page(1);
        bytes.remove(33);
        bad(&write_png("page-1.png", &bytes));
    }
    #[test]
    fn concatenated() {
        let mut bytes = page(1);
        bytes.extend_from_within(..);
        bad(&write_png("page-1.png", &bytes));
    }
    #[test]
    fn no_size() {
        let mut bytes = page(1);
        bytes.truncate(8);
        bad(&write_png("page-1.png", &bytes));
    }
}

mod metadata {
    use super::*;
    #[test]
    fn good() {
        let r = run(
            &png("page-1.png"),
            Some("printf \"Pages: 15\\n\""),
            range(1, 1),
        )
        .unwrap();
        assert_eq!(r.total, Some(15));
    }
    #[test]
    fn args() {
        let r = run(
            &png("page-1.png"),
            Some("test \"$#\" -eq 1; test \"$1\" = input.pdf; echo \"Pages: 3\""),
            range(1, 1),
        )
        .unwrap();
        assert_eq!(r.total, Some(3));
    }
    #[test]
    fn bad() {
        let r = run(&png("page-1.png"), Some("echo \"unknown\""), range(1, 1)).unwrap();
        assert_eq!(r.total, None);
    }
    #[test]
    fn empty() {
        let r = run(&png("page-1.png"), Some("exit 0"), range(1, 1)).unwrap();
        assert_eq!(r.total, None);
    }
    #[test]
    fn status() {
        let r = run(
            &png("page-1.png"),
            Some("echo \"Pages: 3\"; exit 4"),
            range(1, 1),
        )
        .unwrap();
        assert_eq!(r.total, None);
    }
    #[test]
    fn unicode() {
        let r = run(
            &png("page-1.png"),
            Some("echo \"Title: 題\"; echo \"Pages: 4\""),
            range(1, 1),
        )
        .unwrap();
        assert_eq!(r.total, Some(4));
    }
    #[test]
    fn oversize() {
        let r = run(
            &png("page-1.png"),
            Some("/bin/dd if=/dev/zero bs=65537 count=1; echo \"Pages: 3\""),
            range(1, 1),
        )
        .unwrap();
        assert_eq!(r.total, None);
    }
    #[test]
    fn stderr() {
        let r = run(
            &png("page-1.png"),
            Some("echo \"Pages: 8\" >&2"),
            range(1, 1),
        )
        .unwrap();
        assert_eq!(r.total, None);
    }
    #[test]
    fn zero() {
        let r = run(&png("page-1.png"), Some("echo \"Pages: 0\""), range(1, 1)).unwrap();
        assert_eq!(r.total, None);
    }
    #[test]
    fn binary() {
        let r = run(
            &png("page-1.png"),
            Some("printf '\\377\\nPages: 5\\n'"),
            range(1, 1),
        )
        .unwrap();
        assert_eq!(r.total, Some(5));
    }
}

mod ordering {
    use super::*;
    #[test]
    fn numbers() {
        let body = png("page-10.png") + &png("page-9.png");
        let r = run(&body, None, range(9, 10)).unwrap();
        assert_eq!(r.pages.iter().map(|v| v.0).collect::<Vec<_>>(), [9, 10]);
    }
    #[test]
    fn mixed() {
        let body = png("page-003.png") + &png("page-1.png") + &png("page-02.png");
        let r = run(&body, None, range(1, 3)).unwrap();
        assert_eq!(r.pages.iter().map(|v| v.0).collect::<Vec<_>>(), [1, 2, 3]);
    }
    #[test]
    fn full() {
        let body = (1..=25)
            .rev()
            .map(|n| png(&format!("page-{n}.png")))
            .collect::<String>();
        let r = run(&body, None, range(1, 25)).unwrap();
        assert_eq!(r.pages.len(), 25);
    }
    #[test]
    fn stale_info() {
        let r = run(&png("page-3.png"), Some("echo Pages: 2"), range(3, 4)).unwrap();
        assert_eq!(r.total, None);
    }
}

mod installation {
    use super::*;
    #[test]
    fn missing() {
        let t = Temp::new();
        let root = t.0.join("scratch");
        let p = Poppler::new(&t.0.join("absent"), None, &root).unwrap();
        assert_eq!(
            p.render(b"%PDF-", range(1, 1)).err(),
            Some(PdfError::Unavailable)
        );
        assert_eq!(fs::read_dir(root).unwrap().count(), 0);
    }
    #[test]
    fn relative() {
        let t = Temp::new();
        let root = t.0.join("scratch");
        assert!(Poppler::new(Path::new("pdftoppm"), None, &root).is_err());
    }
    #[test]
    fn relative_info() {
        let t = Temp::new();
        let root = t.0.join("scratch");
        assert!(Poppler::new(&t.0.join("tool"), Some(Path::new("pdfinfo")), &root).is_err());
    }
    #[test]
    fn file() {
        let t = Temp::new();
        let root = t.0.join("scratch");
        fs::write(&root, b"data").unwrap();
        assert!(Poppler::new(&t.0.join("tool"), None, &root).is_err());
    }
    #[test]
    fn link() {
        let t = Temp::new();
        let root = t.0.join("scratch");
        symlink(&t.0, &root).unwrap();
        assert!(Poppler::new(&t.0.join("tool"), None, &root).is_err());
    }
    #[test]
    fn changed() {
        let t = Temp::new();
        let root = t.0.join("scratch");
        let p = Poppler::new(&t.0.join("tool"), None, &root).unwrap();
        fs::remove_dir(&root).unwrap();
        symlink(&t.0, &root).unwrap();
        assert_eq!(
            p.render(b"%PDF-", range(1, 1)).err(),
            Some(PdfError::Storage)
        );
    }
    #[test]
    fn permission() {
        let t = Temp::new();
        let root = t.0.join("scratch");
        let f = t.0.join("tool");
        fs::write(&f, b"data").unwrap();
        let p = Poppler::new(&f, None, &root).unwrap();
        assert_eq!(
            p.render(b"%PDF-", range(1, 1)).err(),
            Some(PdfError::Unavailable)
        );
    }
    #[test]
    fn input() {
        let t = Temp::new();
        let root = t.0.join("scratch");
        let p = Poppler::new(&t.0.join("tool"), None, &root).unwrap();
        assert_eq!(
            p.render(b"not a pdf", range(1, 1)).err(),
            Some(PdfError::Payload)
        );
    }
    #[test]
    fn timeout() {
        let t = Temp::new();
        let root = t.0.join("scratch");
        let f = script(&t.0, "slow", "exec /bin/sleep 3");
        let p = Poppler::new(&f, None, &root)
            .unwrap()
            .with_timeouts(Duration::from_millis(30), Duration::ZERO);
        assert_eq!(
            p.render(b"%PDF-", range(1, 1)).err(),
            Some(PdfError::Timeout)
        );
        assert_eq!(fs::read_dir(root).unwrap().count(), 0);
    }
    #[test]
    fn info_timeout() {
        let t = Temp::new();
        let root = t.0.join("scratch");
        let f = script(&t.0, "render", &png("page-1.png"));
        let slow = script(&t.0, "slow", "exec /bin/sleep 3");
        let p = Poppler::new(&f, Some(&slow), &root)
            .unwrap()
            .with_timeouts(Duration::from_secs(4), Duration::from_millis(30));
        let r = p.render(b"%PDF-", range(1, 1)).unwrap();
        assert_eq!(r.total, None);
        assert_eq!(fs::read_dir(root).unwrap().count(), 0);
    }
    #[test]
    fn concurrent() {
        let t = Temp::new();
        let root = t.0.join("scratch");
        let f = script(&t.0, "render", &png("page-1.png"));
        let p = Poppler::new(&f, None, &root).unwrap();
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| {
                    assert_eq!(p.render(b"%PDF-", range(1, 1)).unwrap().pages.len(), 1);
                });
            }
        });
        assert_eq!(fs::read_dir(root).unwrap().count(), 0);
    }
}
