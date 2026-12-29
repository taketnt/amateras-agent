//! Local SSH annotations. The host supplies the connection registry's shared lock.
use crate::utils::files::{atomic_json_write_with, WriteOptions};
use serde_json::{json, Map, Value};
use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

pub const NOTES_NAME: &str = "gateway-connection-notes.json";

pub trait Lease {
    fn still_ours(&self) -> bool;
}

pub fn ssh_target(row: &Value) -> String {
    let user = row["user"].as_str().unwrap_or_default();
    let host = row["host"].as_str().unwrap_or_default();
    let port = match &row["port"] {
        Value::String(s) if !s.is_empty() => s.clone(),
        Value::Number(n) if n.as_i64() != Some(0) => n.to_string(),
        _ => "22".into(),
    };
    format!("{user}@{host}:{port}")
}

#[allow(clippy::type_complexity)]
fn read_doc(path: &Path) -> io::Result<(Map<String, Value>, Option<Vec<u8>>)> {
    let buf = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok((Map::new(), None)),
        Err(e) => return Err(e),
    };
    let data = buf.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&buf);
    let Ok(Value::Object(mut doc)) = serde_json::from_slice::<Value>(data) else {
        return Ok((Map::new(), Some(buf)));
    };
    let mut machines = match doc.remove("machines") {
        Some(Value::Object(m)) => m,
        _ => Map::new(),
    };
    machines.retain(|_, v| v.is_object());
    Ok((machines, None))
}

fn clean(v: &Value, max: usize) -> String {
    v.as_str()
        .unwrap_or_default()
        .split(|c: char| c.is_whitespace() || c.is_ascii_control())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(max)
        .collect::<String>()
        .trim()
        .to_owned()
}

fn facts(raw: &Value) -> Map<String, Value> {
    let mut out = Map::new();
    for key in ["os", "arch", "hostname", "username", "home", "cpu"] {
        let text = clean(&raw[key], 128);
        if !text.is_empty() {
            out.insert(key.into(), Value::String(text));
        }
    }
    for key in ["cores", "memory_gb"] {
        if let Some(n @ 1..=2147483647) = raw[key].as_u64() {
            out.insert(key.into(), json!(n));
        }
    }
    if let Some(gpus) = raw["gpus"].as_array() {
        let names: Vec<_> = gpus
            .iter()
            .take(16)
            .map(|v| clean(v, 128))
            .filter(|s| !s.is_empty())
            .collect();
        if !names.is_empty() {
            out.insert("gpus".into(), json!(names));
        }
    }
    out
}

pub fn with_notes(rows: &[Value], root: &Path) -> Vec<Value> {
    let (notes, _) = read_doc(&root.join(NOTES_NAME)).unwrap_or_default();
    let mut result = rows.to_vec();
    for row in &mut result {
        if row["kind"] != "ssh" {
            continue;
        }
        let Some(note) = row["id"].as_str().and_then(|id| notes.get(id)) else {
            continue;
        };
        let description = clean(&note["description"], 200);
        if !description.is_empty() {
            row["description"] = Value::String(description);
        }
        if note["target"].as_str() == Some(ssh_target(row).as_str()) {
            let known = facts(&note["facts"]);
            if !known.is_empty() {
                row["facts"] = Value::Object(known);
            }
        }
    }
    result
}

pub fn update_note<G: Lease>(
    connection_id: &str,
    root: &Path,
    replace: bool,
    fields: &Map<String, Value>,
    acquire: impl FnOnce(&Path) -> io::Result<G>,
) -> io::Result<()> {
    let path = root.join(NOTES_NAME);
    if fields.is_empty() && !path.try_exists()? {
        return Ok(());
    }
    fs::create_dir_all(root)?;
    let guard = acquire(&path)?;
    let verify = || {
        if guard.still_ours() {
            Ok(())
        } else {
            Err(io::Error::other("lost connection store lock"))
        }
    };
    let (mut machines, corrupt) = read_doc(&path)?;
    let before = machines
        .get(connection_id)
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let mut note = if replace { Map::new() } else { before.clone() };
    for (key, value) in fields {
        let value = match key.as_str() {
            "description" => Value::String(clean(value, 200)),
            "facts" => Value::Object(facts(value)),
            "target" => Value::String(value.as_str().unwrap_or_default().to_owned()),
            _ => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "unknown note field",
                ))
            }
        };
        note.insert(key.clone(), value);
    }
    note.retain(|_, v| match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(s) => !s.is_empty(),
        Value::Object(o) => !o.is_empty(),
        Value::Array(a) => !a.is_empty(),
    });
    if note == before {
        return Ok(());
    }
    machines.remove(connection_id);
    if !note.is_empty() {
        machines.insert(connection_id.into(), Value::Object(note));
    }
    verify()?;
    if let Some(bytes) = corrupt {
        let ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let mut file = options.open(root.join(format!("{NOTES_NAME}.corrupt-{ms}")))?;
        file.write_all(&bytes)?;
        file.sync_all()?;
    }
    atomic_json_write_with(
        &path,
        &json!({"version": 1, "machines": machines}),
        &WriteOptions {
            before_replace: Some(&verify),
            mode: Some(0o600),
            create_mode: Some(0o600),
            ..Default::default()
        },
        false,
        true,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TestLease(bool);
    impl Lease for TestLease {
        fn still_ours(&self) -> bool {
            self.0
        }
    }

    #[test]
    fn address_and_recycled_ids_isolate_notes() {
        let root = std::env::temp_dir().join(format!("amateras-notes-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let data = json!({"target":"@a:22","description":"one\n two","facts":{"cores":8,"password":"omit"}});
        let fields = data.as_object().unwrap();
        assert!(update_note("id", &root, false, fields, |_| Ok(TestLease(false))).is_err());
        assert!(!root.join(NOTES_NAME).exists());
        update_note("id", &root, false, fields, |_| Ok(TestLease(true))).unwrap();
        let rows = [
            json!({"kind":"ssh","id":"id","host":"a"}),
            json!({"kind":"ssh","id":"id","host":"b"}),
        ];
        let known = with_notes(&rows, &root);
        assert_eq!(known[0]["facts"], json!({"cores":8}));
        assert!(known[1]["facts"].is_null());
        assert_eq!(known[1]["description"], "one two");
        update_note("id", &root, true, &Map::new(), |_| Ok(TestLease(true))).unwrap();
        assert_eq!(with_notes(&rows, &root), rows);
        fs::remove_file(root.join(NOTES_NAME)).unwrap();
        fs::remove_dir(root).unwrap();
    }
}
