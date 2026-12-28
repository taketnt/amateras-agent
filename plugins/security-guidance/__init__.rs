//! Deterministic checks on a proposed final file, without filesystem or model access.
use std::path::Path;
#[path = "patterns.rs"]
mod patterns;

pub const MAX_BYTES: usize = 256 * 1024;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Warn,
    Block,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Finding {
    pub id: &'static str,
    pub line: usize,
    pub advice: &'static str,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Report {
    Checked(Vec<Finding>),
    TooLarge,
    InvalidUtf8,
    Binary,
}

impl Report {
    pub fn permits(&self, mode: Mode) -> bool {
        mode == Mode::Warn || matches!(self, Self::Checked(items) if items.is_empty())
    }
}

/// Checked means all enabled rules ran, not that the content is safe.
pub fn inspect(path: &Path, bytes: &[u8]) -> Report {
    if bytes.len() > MAX_BYTES {
        return Report::TooLarge;
    }
    let Ok(text) = std::str::from_utf8(bytes) else {
        return Report::InvalidUtf8;
    };
    if text.contains('\0') {
        return Report::Binary;
    }
    let mut items = Vec::new();
    for (i, line) in text.trim_start_matches('\u{feff}').lines().enumerate() {
        patterns::check(path, line.trim(), i + 1, &mut items);
    }
    Report::Checked(items)
}

/// The trusted caller supplies the destination, policy and commit operation.
/// It must check permissions and reject stale revisions inside the commit.
/// A rejected proposal never invokes commit. Errors from commit remain visible.
pub fn guarded_write<T>(
    path: &Path,
    bytes: &[u8],
    mode: Mode,
    commit: impl FnOnce(&Path, &[u8]) -> T,
) -> Result<(Report, T), Report> {
    let report = inspect(path, bytes);
    if !report.permits(mode) {
        return Err(report);
    }
    Ok((report, commit(path, bytes)))
}
