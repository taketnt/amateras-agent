//! Terminal-independent session picker with explicit deletion confirmation.
use crate::persistence::sqlite::conversation::_store::sessions::classify_session_status;
use rusqlite::{Connection, OptionalExtension};
use serde_json::{json, Value};

pub fn session_status_tag(status: &str) -> &'static str {
    match status {
        "complete" => "done",
        "interrupted" => "intr",
        "error" => "err",
        "empty" => "empty",
        _ => "-",
    }
}

pub fn annotate_session_statuses(db: &Connection, rows: &mut [Value]) {
    let Ok(mut stmt) = db.prepare_cached(
        "SELECT json_extract(body,'$.role'), json_extract(body,'$.tool_calls'), json_extract(body,'$.finish_reason') FROM messages WHERE session_id=?1 AND COALESCE(json_extract(body,'$.active'),1)=1 ORDER BY rowid DESC LIMIT 1"
    ) else { return };
    for row in rows {
        let Some(id) = row["id"].as_str() else {
            continue;
        };
        let status = stmt
            .query_row([id], |r| {
                let role: Option<String> = r.get(0)?;
                let calls: Option<String> = r.get(1)?;
                let finish: Option<String> = r.get(2)?;
                Ok(classify_session_status(
                    role.as_deref().unwrap_or(""),
                    !matches!(calls.as_deref(), None | Some("" | "[]" | "null")),
                    finish.as_deref().unwrap_or(""),
                ))
            })
            .optional();
        if let Ok(value) = status {
            row["_status"] = json!(value.unwrap_or("empty"));
        }
    }
}

pub fn label(row: &Value) -> &str {
    ["title", "preview", "id"]
        .iter()
        .filter_map(|k| row[*k].as_str())
        .map(str::trim)
        .find(|s| !s.is_empty())
        .unwrap_or_default()
}

fn clean(s: &str, n: usize) -> String {
    s.chars().filter(|c| !c.is_control()).take(n).collect()
}

pub fn format_row(row: &Value, width: usize, relative: &str) -> String {
    let size = width.saturating_sub(59).max(20);
    let name = clean(label(row), size);
    let id = clean(row["id"].as_str().unwrap_or_default(), 18);
    let src = clean(row["source"].as_str().unwrap_or_default(), 6);
    let status = session_status_tag(row["_status"].as_str().unwrap_or_default());
    let count = row["message_count"]
        .as_u64()
        .map(|n| n.to_string())
        .unwrap_or_else(|| "-".into());
    format!("{name:<size$}  {status:<5}  {count:>5}  {relative:<10}  {src:<5} {id}")
}

pub enum Key {
    Up,
    Down,
    Enter,
    Escape,
    Backspace,
    Char(char),
}

#[derive(Debug, PartialEq)]
pub enum Outcome {
    Continue,
    Selected(String),
    Cancelled,
    Confirm(String),
    Deleted,
    Guarded,
    Failed,
}

pub struct Browser {
    rows: Vec<Value>,
    indices: Vec<usize>,
    pub query: String,
    pub cursor: usize,
    pub pending: Option<String>,
}

impl Browser {
    pub fn new(rows: Vec<Value>) -> Self {
        let indices = (0..rows.len()).collect();
        Self {
            rows,
            indices,
            query: String::new(),
            cursor: 0,
            pending: None,
        }
    }

    fn refilter(&mut self, reset: bool) {
        let needle = self.query.to_lowercase();
        self.indices = self
            .rows
            .iter()
            .enumerate()
            .filter_map(|(i, r)| {
                ["title", "preview", "id", "source"]
                    .iter()
                    .any(|k| {
                        r[*k]
                            .as_str()
                            .is_some_and(|s| s.to_lowercase().contains(&needle))
                    })
                    .then_some(i)
            })
            .collect();
        self.cursor = if reset {
            0
        } else {
            self.cursor.min(self.indices.len().saturating_sub(1))
        };
    }

    pub fn visible(&self, height: usize) -> impl Iterator<Item = (bool, &Value)> {
        let top = self
            .cursor
            .saturating_sub(height / 2)
            .min(self.indices.len().saturating_sub(height));
        self.indices
            .iter()
            .enumerate()
            .skip(top)
            .take(height)
            .map(move |(i, index)| (i == self.cursor, &self.rows[*index]))
    }

    fn selected(&self) -> Option<String> {
        self.rows.get(*self.indices.get(self.cursor)?)?["id"]
            .as_str()
            .map(str::to_owned)
    }

    #[allow(clippy::type_complexity)]
    pub fn handle_key(
        &mut self,
        key: Key,
        delete: Option<&mut dyn FnMut(&str) -> Result<bool, &'static str>>,
    ) -> Outcome {
        if let Some(id) = self.pending.take() {
            if !matches!(key, Key::Char('y' | 'Y')) || self.selected().as_ref() != Some(&id) {
                return Outcome::Continue;
            }
            let Some(remove) = delete else {
                return Outcome::Failed;
            };
            return match remove(&id) {
                Ok(true) => {
                    self.rows.retain(|row| row["id"] != id.as_str());
                    self.refilter(false);
                    if self.rows.is_empty() {
                        Outcome::Cancelled
                    } else {
                        Outcome::Deleted
                    }
                }
                Err("session_write_guarded" | "session_busy") => Outcome::Guarded,
                _ => Outcome::Failed,
            };
        }
        let n = self.indices.len();
        match key {
            Key::Up if n > 0 => self.cursor = (self.cursor + n - 1) % n,
            Key::Down if n > 0 => self.cursor = (self.cursor + 1) % n,
            Key::Enter => {
                return self
                    .selected()
                    .map_or(Outcome::Cancelled, Outcome::Selected)
            }
            Key::Escape | Key::Char('q') if self.query.is_empty() => return Outcome::Cancelled,
            Key::Escape => {
                self.query.clear();
                self.refilter(true);
            }
            Key::Backspace => {
                self.query.pop();
                self.refilter(true);
            }
            Key::Char('d') if self.query.is_empty() && delete.is_some() && n > 0 => {
                self.pending = self.selected();
                if let Some(id) = &self.pending {
                    return Outcome::Confirm(id.clone());
                }
            }
            Key::Char(c) if !c.is_control() => {
                self.query.push(c);
                self.refilter(true);
            }
            _ => {}
        }
        Outcome::Continue
    }

    pub fn fallback_picker(&self, input: &str) -> Outcome {
        let value = input.trim();
        if matches!(
            value.to_ascii_lowercase().as_str(),
            "" | "q" | "quit" | "exit"
        ) {
            return Outcome::Cancelled;
        }
        value
            .parse::<usize>()
            .ok()
            .and_then(|n| n.checked_sub(1))
            .and_then(|i| self.rows.get(i))
            .and_then(|r| r["id"].as_str())
            .map_or(Outcome::Continue, |id| Outcome::Selected(id.into()))
    }
}

crate::native::inputs::required! {
    Target {
        id,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skips_undone_messages() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE messages(session_id TEXT,body TEXT)")
            .unwrap();
        for row in [
            json!({"role":"user"}),
            json!({"role":"assistant","active":false}),
        ] {
            db.execute("INSERT INTO messages VALUES('s',?)", [row.to_string()])
                .unwrap();
        }
        let mut sessions = [json!({"id":"s"})];
        annotate_session_statuses(&db, &mut sessions);
        assert_eq!(sessions[0]["_status"], "interrupted");
    }

    #[test]
    fn filter_then_escape() {
        let mut b = Browser::new(vec![
            json!({"id":"one","title":"abc"}),
            json!({"id":"two","source":"Slack"}),
        ]);
        b.handle_key(Key::Char('s'), None);
        assert_eq!(
            b.handle_key(Key::Enter, None),
            Outcome::Selected("two".into())
        );
        assert_eq!(b.handle_key(Key::Escape, None), Outcome::Continue);
        assert_eq!(b.handle_key(Key::Escape, None), Outcome::Cancelled);
    }

    #[test]
    fn delete_requires_explicit_yes() {
        let mut b = Browser::new(vec![json!({"id":"one"})]);
        let mut never = |_: &str| -> Result<bool, &'static str> { panic!() };
        assert!(matches!(
            b.handle_key(Key::Char('d'), Some(&mut never)),
            Outcome::Confirm(_)
        ));
        assert_eq!(
            b.handle_key(Key::Enter, Some(&mut never)),
            Outcome::Continue
        );
        assert_eq!(b.fallback_picker("1"), Outcome::Selected("one".into()));
    }
}
