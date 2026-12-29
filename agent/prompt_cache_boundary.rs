use std::{collections::VecDeque, sync::Mutex};
const MAX_ENTRIES: usize = 32;
const MAX_CHARS: usize = 4 * 1024 * 1024;
#[derive(Default)]
pub struct StablePrefixes(Mutex<VecDeque<String>>);
impl StablePrefixes {
    pub fn register_stable_prefix(&self, prefix: &str) {
        if prefix.is_empty() {
            return;
        }
        let mut prefixes = self.0.lock().unwrap();
        prefixes.retain(|s| s != prefix);
        prefixes.push_back(prefix.into());
        let mut total: usize = prefixes.iter().map(|s| s.chars().count()).sum();
        while prefixes.len() > MAX_ENTRIES || (prefixes.len() > 1 && total > MAX_CHARS) {
            total -= prefixes.pop_front().unwrap().chars().count()
        }
    }
    pub fn find_stable_prefix(&self, content: &str) -> Option<String> {
        let mut prefixes = self.0.lock().unwrap();
        let best = prefixes
            .iter()
            .enumerate()
            .filter(|(_, s)| {
                content
                    .strip_prefix(s.as_str())
                    .is_some_and(|tail| !tail.trim().is_empty())
            })
            .max_by_key(|(_, s)| s.len())?
            .0;
        let found = prefixes.remove(best)?;
        prefixes.push_back(found.clone());
        Some(found)
    }
}
