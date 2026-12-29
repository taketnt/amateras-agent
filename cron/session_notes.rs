//! Bounded per-session notes and ordered undo receipts under the cron jobs lock.
use super::{job_definition::JobStore, jobs_normalize::value_text};
use serde_json::Value;
use std::{
    collections::HashSet,
    fs::{self, OpenOptions},
    hash::{BuildHasher, RandomState},
    io::{self, Write},
    path::Path,
};

const MAX_PER_SESSION: usize = 20;
const MAX_UNDO: usize = 200;
const NOTES: &str = "session_notes.json";
const UNDO: &str = "session_undo.json";
type Rows = Vec<(String, Vec<String>)>;

// The undo limit evicts the oldest insertion. Preserve the top-level JSON
// order even when serde_json::Map is compiled with sorted keys.
fn parse(text: &str) -> Option<Rows> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    serde_json::from_str::<Value>(text).ok()?.as_object()?;
    let mut rest = text.trim().strip_prefix('{')?.trim_start();
    let mut rows = Rows::new();
    while !rest.starts_with('}') {
        let mut keys = serde_json::Deserializer::from_str(rest).into_iter::<String>();
        let k = keys.next()?.ok()?;
        rest = rest[keys.byte_offset()..]
            .trim_start()
            .strip_prefix(':')?
            .trim_start();
        let mut items = serde_json::Deserializer::from_str(rest).into_iter::<Value>();
        let item = items.next()?.ok()?;
        rest = rest[items.byte_offset()..].trim_start();
        if let Some(next) = rest.strip_prefix(',') {
            rest = next.trim_start();
        }
        if let Some(a) = item.as_array() {
            rows.push((k, a.iter().map(value_text).collect()));
        }
    }
    Some(rows)
}
fn read(path: &Path) -> Rows {
    fs::read_to_string(path)
        .ok()
        .and_then(|s| parse(&s))
        .unwrap_or_default()
}
fn write(path: &Path, rows: &Rows) -> io::Result<()> {
    if rows.is_empty() {
        return match fs::remove_file(path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            other => other,
        };
    }
    fs::create_dir_all(path.parent().unwrap())?;
    let tmp = path.with_extension(format!("{:016x}.tmp", RandomState::new().hash_one(path)));
    let mut opts = OpenOptions::new();
    opts.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut f = opts.open(&tmp)?;
    let result = (|| -> io::Result<()> {
        f.write_all(b"{")?;
        for (n, (key, notes)) in rows.iter().enumerate() {
            if n != 0 {
                f.write_all(b",")?;
            }
            serde_json::to_writer(&mut f, key)?;
            f.write_all(b":")?;
            serde_json::to_writer(&mut f, notes)?;
        }
        f.write_all(b"}")?;
        f.sync_all()?;
        drop(f);
        fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}
fn update<T>(
    store: &impl JobStore,
    file: &str,
    edit: impl FnOnce(&mut Rows) -> (bool, T),
) -> Result<T, String> {
    let _guard = store.lock_jobs(None)?;
    let path = store.cron_dir().join(file);
    let mut rows = read(&path);
    let (changed, result) = edit(&mut rows);
    if changed {
        write(&path, &rows).map_err(|e| e.to_string())?;
    }
    Ok(result)
}
fn take(rows: &mut Rows, key: &str) -> Vec<String> {
    if let Some(i) = rows.iter().position(|(k, _)| k == key) {
        rows.remove(i).1
    } else {
        Vec::new()
    }
}
fn append(rows: &mut Rows, session_id: &str, note: &str) {
    let mut list = take(rows, session_id);
    list.push(note.into());
    list.drain(..list.len().saturating_sub(MAX_PER_SESSION));
    rows.push((session_id.into(), list));
}
pub fn add_session_note(store: &impl JobStore, session_id: &str, note: &str) -> Result<(), String> {
    if session_id.is_empty() || note.is_empty() {
        return Ok(());
    }
    update(store, NOTES, |rows| {
        append(rows, session_id, note);
        (true, ())
    })
}
pub fn sessions_with_notes(store: &impl JobStore) -> HashSet<String> {
    read(&store.cron_dir().join(NOTES))
        .into_iter()
        .map(|(k, _)| k)
        .collect()
}
pub fn pop_session_notes(store: &impl JobStore, session_id: &str) -> Result<String, String> {
    if session_id.is_empty() || !store.cron_dir().join(NOTES).exists() {
        return Ok(String::new());
    }
    update(store, NOTES, |rows| {
        let list = take(rows, session_id);
        (!list.is_empty(), list.join("\n"))
    })
}
pub fn remember_undo(store: &impl JobStore, job_id: &str, session_id: &str) -> Result<(), String> {
    if job_id.is_empty() || session_id.is_empty() {
        return Ok(());
    }
    update(store, UNDO, |rows| {
        rows.retain(|(k, v)| k != job_id && !v.is_empty());
        for (_, v) in rows.iter_mut() {
            v.truncate(1);
        }
        rows.push((job_id.into(), vec![session_id.into()]));
        rows.drain(..rows.len().saturating_sub(MAX_UNDO));
        (true, ())
    })
}
pub fn note_undo_removal(store: &impl JobStore, job_id: &str, name: &str) -> Result<(), String> {
    let owner = update(store, UNDO, |rows| {
        (true, take(rows, job_id).into_iter().next())
    })?;
    if let Some(id) = owner {
        let title = if name.is_empty() { job_id } else { name };
        add_session_note(
            store,
            &id,
            &format!(
                "[Schedule] The user removed \"{title}\" with Undo; it is no longer scheduled."
            ),
        )?;
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn insertion_order_and_tail_survive_atomic_roundtrip() {
        let dir = std::env::temp_dir().join(format!(
            "aa-notes-{:x}",
            RandomState::new().hash_one("notes")
        ));
        let p = dir.join(NOTES);
        let mut rows = Rows::new();
        append(&mut rows, "z", "改行\n引用符\"");
        for n in 0..22 {
            append(&mut rows, "a", &n.to_string());
        }
        write(&p, &rows).unwrap();
        let mut loaded = read(&p);
        assert_eq!(loaded, rows);
        assert_eq!(take(&mut loaded, "a")[0], "2");
        assert_eq!(loaded[0].0, "z");
        write(&p, &Vec::new()).unwrap();
        assert!(!p.exists());
        fs::remove_dir(dir).unwrap();
    }
}
