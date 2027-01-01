use std::{
    collections::{HashMap, HashSet},
    path::Path,
};
#[derive(Debug, Hash, PartialEq, Eq, Clone, Copy)]
pub enum Event {
    Active,
    Unavailable,
    NoRoot,
    Broken,
    Excluded,
    ProbeFailed,
    Untrusted,
}
#[derive(Default)]
pub struct Announcements(HashMap<Event, HashSet<(String, String)>>);
impl Announcements {
    /// Returns true for a first announcement. Repeats should be logged only at debug level.
    pub fn first(&mut self, kind: Event, server: &str, subject: &str) -> bool {
        let bucket = self.0.entry(kind).or_default();
        let key = (
            server.to_owned(),
            if kind == Event::ProbeFailed {
                String::new()
            } else {
                subject.to_owned()
            },
        );
        if bucket.contains(&key) {
            return false;
        }
        if bucket.len() >= 512 {
            bucket.clear()
        }
        bucket.insert(key)
    }
    pub fn reset(&mut self) {
        self.0.clear()
    }
}
pub fn short_path(path: &Path) -> String {
    let cwd = std::env::current_dir().ok();
    cwd.and_then(|dir| path.strip_prefix(dir).ok())
        .unwrap_or(path)
        .display()
        .to_string()
}

pub const ANNOUNCE_CAP: usize = 512;
