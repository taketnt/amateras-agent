//! Read-only advice for undo and rollback. A missing or unreadable checkpoint
//! must never turn a successful conversation undo into a failure.
use serde_json::{json, Value};
use std::{
    collections::BTreeSet,
    fs,
    hash::{BuildHasher, RandomState},
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

const MAX_NAMED_FILES: usize = 8;

/// The caller supplies the profile's shadow Git store, not the project repository.
pub struct UndoContext<'a> {
    pub store: &'a Path,
    pub enabled: bool,
    pub max_snapshots: usize,
    pub backend_supported: &'a dyn Fn(&str) -> bool,
}

fn clock(text: &str) -> Option<f64> {
    let (time, frac) = text
        .split_once(['.', ','])
        .map_or((text, None), |(t, f)| (t, Some(f)));
    if time.contains(':') && !time.split(':').all(|v| v.len() == 2) {
        return None;
    }
    let digits = time.replace(':', "");
    if !matches!(digits.len(), 2 | 4 | 6) || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let hour = digits[..2].parse::<u32>().ok()?;
    let min = digits.get(2..4).unwrap_or("00").parse::<u32>().ok()?;
    let sec = digits.get(4..6).unwrap_or("00").parse::<u32>().ok()?;
    if hour >= 24 || min >= 60 || sec >= 60 {
        return None;
    }
    let mut result = (hour * 3600 + min * 60 + sec) as f64;
    if let Some(f) = frac {
        if f.is_empty() || !f.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let n = f.len().min(6);
        result += f[..n].parse::<u32>().ok()? as f64 / 10_f64.powi(n as i32);
    }
    Some(result)
}

fn iso_timestamp(text: &str) -> Option<f64> {
    let date_len = if text.get(4..5)? == "-" { 10 } else { 8 };
    let date = text.get(..date_len)?;
    if date_len == 10 && date.get(7..8)? != "-" {
        return None;
    }
    let digits = date.replace('-', "");
    if digits.len() != 8 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let year = digits[..4].parse::<i64>().ok()?;
    let month = digits[4..6].parse::<usize>().ok()?;
    let day = digits[6..].parse::<i64>().ok()?;
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let lengths = [
        31,
        28 + i64::from(leap),
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    if year == 0 || !(1..=12).contains(&month) || !(1..=lengths[month - 1]).contains(&day) {
        return None;
    }
    let y = year - 1;
    let days = y * 365 + y / 4 - y / 100 + y / 400 - 719162
        + lengths[..month - 1].iter().sum::<i64>()
        + day
        - 1;
    let midnight = (days * 86400) as f64;
    let tail = &text[date_len..];
    if tail.is_empty() {
        return Some(midnight);
    }
    let time = tail.strip_prefix(['T', 't', ' '])?;
    let (local, offset) = if let Some(t) = time.strip_suffix('Z') {
        (t, 0.)
    } else if let Some(i) = time.find(['+', '-']) {
        let sign = if time.as_bytes()[i] == b'-' { -1. } else { 1. };
        (&time[..i], sign * clock(&time[i + 1..])?)
    } else {
        (time, 0.)
    };
    Some(midnight + clock(local)? - offset)
}

fn epoch(value: &Value) -> Option<f64> {
    if let Some(s) = value.as_str() {
        return iso_timestamp(s.trim());
    }
    value.as_f64().filter(|v| v.is_finite() && *v > 0.)
}

fn summary(row: &Value) -> bool {
    if row["_compressed_summary"] == true {
        return true;
    }
    let text = match &row["content"] {
        Value::String(s) => s.to_owned(),
        Value::Array(parts) => parts.iter().filter_map(|p| p["text"].as_str()).collect(),
        _ => return false,
    };
    let content = text
        .split_once("[END OF PRIOR CONTEXT — COMPACTION SUMMARY BELOW]")
        .map_or(text.as_str(), |(_, s)| s)
        .trim_start();
    content.starts_with("[CONTEXT SUMMARY]:")
        || content.starts_with("[CONTEXT COMPACTION — REFERENCE ONLY] Earlier turns were compacted")
}

pub fn undo_span_start(target_timestamp: &Value, kept_history: &[Value]) -> Option<f64> {
    kept_history
        .iter()
        .filter(|row| row.is_object() && !summary(row))
        .filter_map(|row| epoch(&row["timestamp"]))
        .chain(epoch(target_timestamp))
        .reduce(f64::max)
}

pub fn rollback_rewinds_newest_turn(
    history: &[Value],
    user_indices: &[usize],
    taken: Option<(f64, bool)>,
) -> bool {
    let Some(&index) = user_indices.last() else {
        return false;
    };
    let Some((when, exact)) = taken else {
        return true;
    };
    let cutoff = if exact { when } else { when.floor() + 1. };
    let mut seen = false;
    for row in history.iter().skip(index) {
        if !row.is_object()
            || summary(row)
            || matches!(
                row["display_kind"].as_str(),
                Some("model_switch" | "personality_switch")
            )
        {
            continue;
        }
        seen = true;
        if epoch(&row["timestamp"]).is_none_or(|t| t >= cutoff) {
            return true;
        }
    }
    !seen
}

fn span_base_tree(log: &str, since: f64) -> Option<&str> {
    let mut in_span = false;
    let mut base = None;
    let mut oldest = None;
    for line in log.lines() {
        let Some((tree, time)) = line.split_once('|') else {
            continue;
        };
        let Ok(t) = time.parse::<u64>() else {
            continue;
        };
        if tree.is_empty() {
            continue;
        }
        in_span |= t as f64 >= since.floor();
        if t as f64 <= since && base.is_none() {
            base = Some(tree);
        }
        oldest = Some(tree);
    }
    if in_span {
        base.or(oldest)
    } else {
        None
    }
}

fn taken_at(log: &str) -> Option<(f64, bool)> {
    let (second, body) = log.split_once('\0').unwrap_or((log, ""));
    for line in body.lines() {
        let Some((k, v)) = line.split_once(':') else {
            continue;
        };
        if matches!(k.trim(), "Amateras-Taken-At" | "Hermes-Taken-At") {
            if let Ok(t) = v.trim().parse::<f64>() {
                if t.is_finite() && t > 0. {
                    return Some((t, true));
                }
            }
        }
    }
    Some((second.trim().parse::<u64>().ok()? as f64, false))
}

fn valid_hash(s: &str) -> bool {
    (4..=64).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_hexdigit())
}

struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn git(store: &Path, cwd: &Path, args: &[&str], index: Option<&Path>) -> Option<String> {
    let null = if cfg!(windows) { "NUL" } else { "/dev/null" };
    let mut cmd = Command::new("git");
    cmd.current_dir(cwd)
        .env_clear()
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    for key in ["PATH", "SystemRoot", "TEMP", "TMP", "LANG"] {
        if let Some(v) = std::env::var_os(key) {
            cmd.env(key, v);
        }
    }
    cmd.env("GIT_DIR", store)
        .env("GIT_WORK_TREE", cwd)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", null)
        .env("GIT_CONFIG_SYSTEM", null)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_NO_LAZY_FETCH", "1")
        .args([
            "-c",
            "core.fsmonitor=false",
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "protocol.allow=never",
        ])
        .args(args);
    if let Some(index) = index {
        cmd.env("GIT_INDEX_FILE", index);
        if args[0] != "read-tree" {
            if let Ok(base) = store.parent()?.strip_prefix(cwd) {
                if let Some(name) = base.file_name() {
                    let lock = base.with_file_name(format!(".{}.lock", name.to_str()?));
                    cmd.arg("--");
                    for path in [base, lock.as_path()] {
                        cmd.arg(format!(
                            ":(exclude,literal){}",
                            path.to_str()?.replace('\\', "/")
                        ));
                    }
                }
            }
        }
    }
    let seconds = std::env::var("AMATERAS_CHECKPOINT_TIMEOUT")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(30)
        .clamp(10, 60);
    let deadline = Instant::now() + Duration::from_secs(seconds);
    let mut child = cmd.spawn().ok()?;
    let stdout = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut data = String::new();
        stdout
            .take(32 * 1024 * 1024 + 1)
            .read_to_string(&mut data)
            .ok()?;
        (data.len() <= 32 * 1024 * 1024).then_some(data)
    });
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => return reader.join().ok().flatten(),
            Ok(Some(_)) => return None,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

fn changed_files(store: &Path, cwd: &Path, tree: &str) -> Option<Vec<String>> {
    if !valid_hash(tree) {
        return None;
    }
    let path = store.join(format!(
        "undo-hint-{:016x}",
        RandomState::new().hash_one(tree)
    ));
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(&path).ok()?;
    let scratch = Scratch(path);
    let index = scratch.0.join("index");
    git(store, cwd, &["read-tree", tree], Some(&index))?;
    let changed = git(
        store,
        cwd,
        &[
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "--name-only",
            "-z",
        ],
        Some(&index),
    )?;
    let new = git(
        store,
        cwd,
        &["ls-files", "--others", "--exclude-standard", "-z"],
        Some(&index),
    )?;
    let paths: BTreeSet<_> = changed
        .split('\0')
        .chain(new.split('\0'))
        .filter(|s| !s.is_empty())
        .collect();
    Some(paths.into_iter().map(str::to_owned).collect())
}

pub fn checkpoint_taken_at(store: &Path, cwd: &Path, commit: &str) -> Option<(f64, bool)> {
    if !valid_hash(commit) || !store.join("HEAD").is_file() {
        return None;
    }
    let out = git(
        &store.canonicalize().ok()?,
        &cwd.canonicalize().ok()?,
        &["log", "-1", "--format=%at%x00%B", commit, "--"],
        None,
    )?;
    taken_at(&out)
}

fn collect_changes(context: &UndoContext<'_>, cwd: &Path, since: f64) -> Option<Vec<String>> {
    let store = context.store.canonicalize().ok()?;
    if !store.join("HEAD").is_file() {
        return None;
    }
    let cwd = cwd.canonicalize().ok()?;
    let project = super::manager::project_hash(&cwd).ok()?;
    let reference = format!("refs/amateras/{project}");
    let count = context.max_snapshots.max(1).to_string();
    let log = git(
        &store,
        &cwd,
        &["log", &reference, "--format=%T|%at", "-n", &count, "--"],
        None,
    )?;
    changed_files(&store, &cwd, span_base_tree(&log, since)?)
}

/// Supply Some("default") for the regular backend check. None indicates
/// the caller already checked support within the active task scope.
pub fn undo_changed_files(
    context: Option<&UndoContext<'_>>,
    cwd: &Path,
    since: &Value,
    task_id: Option<&str>,
) -> Vec<String> {
    let Some(ctx) = context.filter(|c| c.enabled) else {
        return Vec::new();
    };
    let Some(t) = epoch(since) else {
        return Vec::new();
    };
    if task_id.is_some_and(|id| !(ctx.backend_supported)(id)) {
        return Vec::new();
    }
    collect_changes(ctx, cwd, t).unwrap_or_default()
}

pub fn format_undo_rollback_hint(files: &[String]) -> String {
    format_undo_rollback_hint_for_locale(files, "en")
}

pub fn format_undo_rollback_hint_for_locale(files: &[String], locale: &str) -> String {
    if files.is_empty() {
        return String::new();
    }
    let count = files.len().min(MAX_NAMED_FILES);
    let mut named = files[..count].join(", ");
    let ja = locale
        .split(['-', '_'])
        .next()
        .is_some_and(|s| s.eq_ignore_ascii_case("ja"));
    if files.len() > count {
        let more = files.len() - count;
        if ja {
            named.push_str(&format!(" ほか {more} 件"));
        } else {
            named.push_str(&format!(" +{more} more"));
        }
    }
    if ja {
        format!("↶ 取り消したターンで変更されたファイル: {named}。/rollback でチェックポイントを一覧表示し、1 つを復元してください。")
    } else {
        format!("↶ Files changed in the undone turns: {named}. Run /rollback to see checkpoints and restore them.")
    }
}

pub fn undo_hint_payload(
    context: Option<&UndoContext<'_>>,
    cwd: &Path,
    since: &Value,
    task_id: Option<&str>,
) -> Option<Value> {
    let files = undo_changed_files(context, cwd, since, task_id);
    if files.is_empty() {
        return None;
    }
    Some(json!({"files":files,"text":format_undo_rollback_hint(&files)}))
}

crate::native::inputs::fields! {
    Message {
        timestamp,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queued_prompt_and_compaction() {
        let rows = json!([
            {"timestamp":"1970-01-01T09:00:04.250+09:00"},
            {"timestamp":99,"_compressed_summary":true},
            {"timestamp":100,"content":"[CONTEXT SUMMARY]: retained"}
        ]);
        assert_eq!(
            undo_span_start(&json!(3), rows.as_array().unwrap()),
            Some(4.25)
        );
        assert_eq!(undo_span_start(&json!(true), &[]), None);
        assert_eq!(undo_span_start(&json!(0), &[]), None);
    }

    #[test]
    fn keep_ambiguous_same_second() {
        let rows = [
            json!({"timestamp":10.7}),
            json!({"timestamp":11,"display_kind":"model_switch"}),
        ];
        assert!(!rollback_rewinds_newest_turn(
            &rows,
            &[0],
            Some((10., false))
        ));
        assert!(rollback_rewinds_newest_turn(
            &rows,
            &[0],
            Some((10.6, true))
        ));
        assert!(!rollback_rewinds_newest_turn(&rows, &[], None));
        assert!(rollback_rewinds_newest_turn(
            &[json!({})],
            &[0],
            Some((99., true))
        ));
    }

    #[test]
    fn select_only_when_the_span_took_a_snapshot() {
        let log = "abc1|12\nabc2|11\nabc3|9\n";
        assert_eq!(span_base_tree(log, 13.), None);
        assert_eq!(span_base_tree(log, 11.8), Some("abc2"));
        assert_eq!(span_base_tree(log, 8.), Some("abc3"));
        assert_eq!(
            taken_at("10\0snapshot\nAmateras-Taken-At: 10.2"),
            Some((10.2, true))
        );
        assert_eq!(taken_at("10\0snapshot"), Some((10., false)));
        assert_eq!(taken_at("10\0Hermes-Taken-At: NaN"), Some((10., false)));
        assert!(!valid_hash("--all"));
    }

    #[test]
    fn disabled_backend_and_bounded_hint() {
        let ctx = UndoContext {
            store: Path::new("."),
            enabled: true,
            max_snapshots: 3,
            backend_supported: &|_| false,
        };
        assert!(
            undo_hint_payload(Some(&ctx), Path::new("."), &json!(1), Some("default")).is_none()
        );
        assert!(format_undo_rollback_hint(&[]).is_empty());
        let files: Vec<_> = (0..10).map(|n| format!("file{n}")).collect();
        assert!(format_undo_rollback_hint(&files).contains("file7 +2 more"));
        assert!(format_undo_rollback_hint_for_locale(&files, "ja-JP").contains("ほか 2 件"));
    }
}
