//! Per-query cache. Exact-value checks always precede lookup.
use super::exact_stream::ExactValueStreamScrubber;
use std::collections::HashMap;

#[derive(Default)]
pub struct DerivedTextCache {
    entries: HashMap<String, Option<String>>,
    chars: usize,
    generation: u64,
}
impl DerivedTextCache {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn redact(
        &mut self,
        text: &str,
        exact: &ExactValueStreamScrubber,
        generation: u64,
        strict: impl Fn(&str) -> Result<String, &'static str>,
    ) -> Result<String, &'static str> {
        let key = exact.redact_exact_values(text)?;
        if self.generation != generation {
            self.generation = generation;
            self.entries.clear();
            self.chars = 0;
        }
        if let Some(hit) = self.entries.get(&key) {
            return exact.redact_exact_values(hit.as_deref().unwrap_or(&key));
        }
        let result = exact.redact_exact_values(&strict(&key)?)?;
        let cost = key.chars().count()
            + if result == key {
                0
            } else {
                result.chars().count()
            };
        if self.entries.len() < 256 && self.chars.saturating_add(cost) <= 1_000_000 {
            let change = (result != key).then(|| result.clone());
            self.entries.insert(key, change);
            self.chars += cost;
        }
        Ok(result)
    }
}
