//! Profile-scoped log paths and streaming multiline filters.
use crate::cron::jobs_time::parse_aware;
use std::{
    io::{self, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
};

pub const LOG_FILES: &[(&str, &str)] = &[
    ("agent", "agent.log"),
    ("errors", "errors.log"),
    ("gateway", "gateway.log"),
    ("gui", "gui.log"),
    ("desktop", "desktop.log"),
    ("update", "update.log"),
    ("handoff", "desktop-update-handoff.log"),
    ("mcp", "mcp-stderr.log"),
];
const LEVELS: [&str; 5] = ["DEBUG", "INFO", "WARNING", "ERROR", "CRITICAL"];

pub fn log_file_path(name: &str, home: &Path, root: &Path) -> Option<PathBuf> {
    let (_, file) = LOG_FILES.iter().find(|(key, _)| *key == name)?;
    let base = if matches!(name, "handoff" | "update") {
        root
    } else {
        home
    };
    Some(base.join("logs").join(file))
}

pub fn parse_since(s: &str, now: f64) -> Option<f64> {
    let s = s.trim();
    let unit = match s.chars().last()?.to_ascii_lowercase() {
        's' => 1,
        'm' => 60,
        'h' => 3600,
        'd' => 86400,
        _ => return None,
    };
    let digits = s[..s.len() - 1].trim_end();
    if !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some(now - digits.parse::<u64>().ok()?.checked_mul(unit)? as f64)
}

/// Log timestamps have no offset. Supply the comparison time on the same wall clock.
pub fn parse_line_timestamp(line: &str) -> Option<f64> {
    let i = line.as_bytes().windows(19).position(|s| {
        s.iter().enumerate().all(|(i, c)| match i {
            4 | 7 => *c == b'-',
            10 => matches!(*c, b'T' | b' '),
            13 | 16 => *c == b':',
            _ => c.is_ascii_digit(),
        })
    })?;
    parse_aware(&format!("{}Z", line[i..i + 19].replace(' ', "T")))
}

fn level_field(line: &str) -> Option<(usize, &str)> {
    for (i, c) in line.char_indices().filter(|(_, c)| c.is_whitespace()) {
        let tail = &line[i + c.len_utf8()..];
        for (n, level) in LEVELS.iter().enumerate() {
            if let Some(end) = tail
                .strip_prefix(*level)
                .filter(|p| p.starts_with(char::is_whitespace))
            {
                return Some((n, end.trim_start()));
            }
        }
    }
    None
}

pub fn extract_level(line: &str) -> Option<&'static str> {
    Some(LEVELS[level_field(line)?.0])
}

pub fn extract_logger_name(line: &str) -> Option<&str> {
    let (_, mut rest) = level_field(line)?;
    if rest.starts_with('[') {
        rest = rest.split_once(']')?.1.trim_start();
    }
    let name = rest.split_whitespace().next()?.rsplit_once(':')?.0;
    Some(name.strip_prefix("amateras_agent.").unwrap_or(name))
}

fn prefixes(component: &str) -> Option<&'static [&'static str]> {
    Some(match component {
        "gateway" => &[
            "gateway",
            "amateras_plugins",
            "plugins.platforms",
            "agent.memory_caller_scope",
        ],
        "agent" => &["agent", "run_agent", "model_tools", "batch_runner"],
        "tools" => &[
            "tools",
            "browser",
            "speech",
            "utils.url_safety",
            "approval",
            "bots",
            "terminal_backends",
        ],
        "cli" => &["amateras_cli", "cli"],
        "cron" => &["cron"],
        "gui" => &[
            "amateras_cli.web_server",
            "amateras_cli.pty_bridge",
            "amateras_cli.desktop",
            "tui_gateway",
            "uvicorn",
        ],
        _ => return None,
    })
}

#[derive(Default)]
pub struct LineFilter {
    min: Option<usize>,
    since: Option<f64>,
    session: Option<String>,
    components: Option<&'static [&'static str]>,
    carry: Option<bool>,
}

impl LineFilter {
    pub fn new(
        level: Option<&str>,
        session: Option<&str>,
        since: Option<f64>,
        component: Option<&str>,
    ) -> Result<Self, &'static str> {
        let min = level
            .map(|s| {
                LEVELS
                    .iter()
                    .position(|l| l.eq_ignore_ascii_case(s))
                    .ok_or("invalid level")
            })
            .transpose()?;
        let components = component
            .map(|s| prefixes(&s.to_ascii_lowercase()).ok_or("unknown component"))
            .transpose()?;
        Ok(Self {
            min,
            since,
            session: session.map(str::to_owned),
            components,
            carry: None,
        })
    }

    pub fn accepts(&mut self, line: &str) -> bool {
        let ts = parse_line_timestamp(line);
        if ts.is_none() {
            if let Some(keep) = self.carry {
                return keep;
            }
            if self.since.is_some() || self.min.is_some() {
                return false;
            }
        }
        let ok = ts.zip(self.since).is_none_or(|(t, l)| t >= l)
            && self
                .min
                .is_none_or(|m| level_field(line).is_none_or(|(n, _)| n >= m))
            && self.session.as_deref().is_none_or(|s| line.contains(s))
            && self.components.is_none_or(|p| {
                extract_logger_name(line).is_some_and(|n| p.iter().any(|s| n.starts_with(*s)))
            });
        if ts.is_some() {
            self.carry = Some(ok);
        }
        ok
    }
}

pub fn tail_log(
    file: &mut (impl Read + Seek),
    n: usize,
    mut filter: LineFilter,
    mut redact: impl FnMut(&str) -> String,
) -> io::Result<Vec<String>> {
    let filtered = filter.min.is_some()
        || filter.since.is_some()
        || filter.session.is_some()
        || filter.components.is_some();
    let count = if filtered {
        n.saturating_mul(20).max(2000)
    } else {
        n
    };
    let size = file.seek(SeekFrom::End(0))?;
    let mut pos = size;
    let mut blocks = Vec::new();
    let mut lines = 0;
    let mut cap = 8192;
    while pos > 0 && lines <= count.saturating_add(1) {
        let length = pos.min(cap);
        pos -= length;
        file.seek(SeekFrom::Start(pos))?;
        let mut data = vec![0u8; length as usize];
        file.read_exact(&mut data)?;
        lines += data.iter().filter(|b| **b == b'\n').count();
        blocks.push(data);
        cap = (cap * 2).min(65536);
    }
    blocks.reverse();
    let data = blocks.concat();
    let raw = String::from_utf8_lossy(&data);
    let rows: Vec<_> = raw
        .trim_start_matches('\u{feff}')
        .split_inclusive('\n')
        .filter(|s| size <= 1_048_576 || !s.trim().is_empty())
        .collect();
    let mut result: Vec<_> = rows
        .iter()
        .skip(rows.len().saturating_sub(count))
        .filter(|line| filter.accepts(line))
        .map(|s| redact(s))
        .collect();
    result.drain(..result.len().saturating_sub(n));
    Ok(result)
}

pub fn size_label(n: u64) -> String {
    match n {
        0..=1023 => format!("{n}B"),
        1024..=1048575 => format!("{:.1}KB", n as f64 / 1024.),
        _ => format!("{:.1}MB", n as f64 / 1048576.),
    }
}

pub fn age_label(seconds: i64, date: &str) -> String {
    match seconds {
        ..=59 => "just now".into(),
        60..=3599 => format!("{}m ago", seconds / 60),
        3600..=86399 => format!("{}h ago", seconds / 3600),
        _ => date.into(),
    }
}

crate::native::patterns::compiled!(TS_PATTERN, r#"(\d{4}-\d{2}-\d{2}[T ]\d{2}:\d{2}:\d{2})"#);

crate::native::patterns::compiled!(LEVEL_PATTERN, r#"\s(DEBUG|INFO|WARNING|ERROR|CRITICAL)\s"#);

crate::native::patterns::compiled!(
    LOGGER_NAME_PATTERN,
    r#"\s(?:DEBUG|INFO|WARNING|ERROR|CRITICAL)(?:\s+\[.*?\])?\s+(\S+):"#
);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multiline_carries_the_header_decision() {
        let mut f = LineFilter::new(Some("error"), Some("s1"), None, Some("gateway")).unwrap();
        assert!(!f.accepts("initial fragment"));
        assert!(f.accepts("2025-02-01 00:01:02 ERROR [s1] plugins.platforms.line: fail"));
        assert!(f.accepts("trace"));
        assert!(!f.accepts("2025-02-01T00:01:03 INFO [s1] gateway: ready"));
        assert!(!f.accepts("ignored"));
        assert_eq!(parse_since("2 M", 180.), Some(60.));
    }
}
