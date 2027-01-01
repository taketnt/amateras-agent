use std::io::{self, BufRead, Write};

pub const EXTERNAL_SUPERVISOR_FLAG: &str = "--external-supervisor";

pub fn stamp_line(line: &str, now: impl FnOnce() -> String) -> String {
    let line = line.trim_end_matches(['\r', '\n']);
    let pattern = b"0000-00-00 00:00:00,000";
    let stamped = line.get(..pattern.len()).is_some_and(|head| {
        head.bytes().zip(pattern).all(|(b, &p)| {
            if p == b'0' {
                b.is_ascii_digit()
            } else {
                b == p
            }
        }) && line[pattern.len()..]
            .chars()
            .next()
            .is_none_or(char::is_whitespace)
    });
    if stamped {
        format!("{line}\n")
    } else {
        format!("{} {line}\n", now())
    }
}

pub fn copy_timestamped(
    mut input: impl BufRead,
    mut output: impl Write,
    mut now: impl FnMut() -> String,
) -> io::Result<()> {
    let mut buf = Vec::new();
    while input.read_until(b'\n', &mut buf)? != 0 {
        output.write_all(stamp_line(&String::from_utf8_lossy(&buf), &mut now).as_bytes())?;
        output.flush()?;
        buf.clear();
    }
    Ok(())
}

pub fn child_launchd_label<'a>(xpc: &'a str, inherited: &'a str) -> Option<&'a str> {
    [xpc, inherited]
        .into_iter()
        .map(str::trim)
        .find(|s| s.starts_with("ai.amateras"))
}

pub fn prepare_child_command(argv: &mut Vec<String>, xpc: &str, gateway_run: bool) {
    if gateway_run
        && !matches!(xpc.trim(), "" | "0")
        && !argv.iter().any(|s| s == EXTERNAL_SUPERVISOR_FLAG)
    {
        argv.push(EXTERNAL_SUPERVISOR_FLAG.into());
    }
}

pub fn child_returncode_for_supervisor(code: i32, gateway_run: bool) -> i32 {
    match code {
        n if n < 0 => 128i32.saturating_sub(n),
        78 if gateway_run => 0,
        n => n,
    }
}

#[test]
fn preserves_existing_stamp_and_partial_final_line() {
    let mut out = vec![];
    copy_timestamped(&b"2026-01-01 01:02:03,004 ok\r\nend"[..], &mut out, || {
        "T".into()
    })
    .unwrap();
    assert_eq!(out, b"2026-01-01 01:02:03,004 ok\nT end\n");
    assert_eq!(child_returncode_for_supervisor(-15, true), 143);
    assert_eq!(child_returncode_for_supervisor(78, false), 78);
}

crate::native::patterns::compiled!(
    TIMESTAMP_PREFIX_PATTERN,
    r#"\A(?:^\d{4}-\d{2}-\d{2} \d{2}:\d{2}:\d{2},\d{3}(?:\s|$))"#
);

pub const STDOUT_DRAIN_TIMEOUT_S: f64 = 5.0;
