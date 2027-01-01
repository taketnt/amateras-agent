use std::{
    collections::BTreeMap,
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    time::Duration,
};
pub const TAIL_LINES: usize = 20;
pub const TAIL_CHARS: usize = 2000;
pub fn transcript_tail(path: &Path, lines: usize, chars: usize) -> Option<String> {
    if lines == 0 || chars == 0 || !path.symlink_metadata().ok()?.is_file() {
        return None;
    }
    let mut file = std::fs::File::open(path).ok()?;
    let size = file.metadata().ok()?.len();
    let limit = chars.min(1_000_000) as u64 * 4;
    file.seek(SeekFrom::Start(size.saturating_sub(limit)))
        .ok()?;
    let mut data = vec![];
    file.take(limit).read_to_end(&mut data).ok()?;
    let text = String::from_utf8_lossy(&data);
    let mut tail = text.lines().rev().take(lines).collect::<Vec<_>>();
    tail.reverse();
    let joined = tail.join("\n");
    let s = joined.trim();
    if s.is_empty() {
        return None;
    }
    let len = s.chars().count();
    Some(if len > chars {
        format!("…{}", s.chars().skip(len - chars).collect::<String>())
    } else {
        s.into()
    })
}
pub fn transcript_tails(paths: &BTreeMap<String, PathBuf>) -> BTreeMap<String, String> {
    paths
        .iter()
        .filter_map(|(k, p)| Some((k.clone(), transcript_tail(p, TAIL_LINES, TAIL_CHARS)?)))
        .collect()
}
pub fn git_state_hint(
    cwd: &Path,
    mut run: impl FnMut(&Path, &[&str], Duration) -> Option<String>,
) -> Option<String> {
    if !cwd.is_dir() {
        return None;
    }
    let limit = Duration::from_secs(5);
    let head = run(cwd, &["log", "-1", "--format=%h %s"], limit)?;
    let branch =
        run(cwd, &["rev-parse", "--abbrev-ref", "HEAD"], limit).unwrap_or_else(|| "?".into());
    let dirty = run(cwd, &["status", "--porcelain"], limit)
        .map(|s| s.lines().count().to_string())
        .unwrap_or_else(|| "?".into());
    Some(format!(
        "{} @ {} ({dirty} uncommitted file(s)) in {}",
        branch.trim(),
        head.trim(),
        cwd.display()
    ))
}

pub const GIT_TIMEOUT_S: usize = 5;
