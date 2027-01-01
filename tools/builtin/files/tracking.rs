use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};
#[derive(Default)]
struct Coverage {
    version: String,
    ranges: Vec<(usize, usize)>,
    redacted: bool,
}
#[derive(Default)]
pub struct Tracker {
    coverage: BTreeMap<String, Coverage>,
    missing: BTreeMap<(String, String), Instant>,
    failures: BTreeMap<String, usize>,
    last: Option<String>,
    consecutive: usize,
}
impl Tracker {
    pub fn note_read_coverage(
        &mut self,
        path: &str,
        version: &str,
        start: usize,
        end: usize,
        total: usize,
        redacted: bool,
    ) -> (bool, bool) {
        if self.coverage.len() >= 1000 && !self.coverage.contains_key(path) {
            self.coverage.pop_first();
        }
        let c = self.coverage.entry(path.into()).or_default();
        if c.version != version || c.ranges.len() > 256 {
            *c = Coverage {
                version: version.into(),
                ..Default::default()
            };
        }
        c.redacted |= redacted;
        if start <= end {
            c.ranges.push((start, end));
        }
        c.ranges.sort_unstable();
        let mut merged = Vec::<(usize, usize)>::new();
        for &(s, e) in &c.ranges {
            if let Some(last) = merged.last_mut().filter(|p| p.1.saturating_add(1) >= s) {
                last.1 = last.1.max(e);
            } else {
                merged.push((s, e));
            }
        }
        c.ranges = merged;
        (
            total > 0
                && c.ranges
                    .first()
                    .is_some_and(|(s, e)| *s <= 1 && *e >= total),
            c.redacted,
        )
    }
    pub fn record_not_found(&mut self, kind: &str, path: &str) {
        self.missing
            .insert((kind.into(), path.into()), Instant::now());
        if self.missing.len() > 500 {
            if let Some(k) = self
                .missing
                .iter()
                .min_by_key(|(_, v)| **v)
                .map(|(k, _)| k.clone())
            {
                self.missing.remove(&k);
            }
        }
    }
    pub fn not_found(&self, kind: &str, path: &str) -> bool {
        self.missing
            .get(&(kind.into(), path.into()))
            .is_some_and(|t| t.elapsed() < Duration::from_secs(60))
    }
    pub fn record_patch_failure(&mut self, path: &str) -> usize {
        if self.failures.len() >= 64 && !self.failures.contains_key(path) {
            self.failures.pop_first();
        }
        let n = self.failures.entry(path.into()).or_default();
        *n += 1;
        *n
    }
    pub fn invalidate(&mut self, path: &str) {
        self.coverage.remove(path);
        self.failures.remove(path);
        self.missing.retain(|(_, p), _| p != path);
        self.last = None;
    }
    pub fn bump_consecutive(&mut self, key: &str, programmatic: bool) -> usize {
        if programmatic {
            return 1;
        }
        if self.last.as_deref() == Some(key) {
            self.consecutive += 1;
        } else {
            self.last = Some(key.into());
            self.consecutive = 1;
        }
        self.consecutive
    }
    pub fn notify_other_tool_call(&mut self) {
        self.last = None;
        self.consecutive = 0;
        self.missing.clear();
    }
}

pub const PATCH_FAILURE_PATHS_CAP: usize = 64;
pub const READ_HISTORY_CAP: usize = 500;
pub const DEDUP_CAP: usize = 1000;
pub const READ_COVERAGE_CAP: usize = 1000;
pub const NOT_FOUND_CAP: usize = 500;
pub const NOT_FOUND_TTL_SECONDS: f64 = 60.0;
pub const READ_COVERAGE_RANGES_CAP: usize = 256;

crate::native::inputs::fields! {
    @module runtime_inputs;
    TaskData {
        dedup,
    }
}

crate::native::inputs::required! {
    Entry {
        ranges,
        redacted,
        version,
    }
    TaskData {
        consecutive,
        dedup,
        dedup_generation_reads,
        dedup_hits,
        last_key,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    TaskData {
        dedup_hits ["dedup_hits"],
    }
}

crate::native::inputs::edits! {
    TaskData {
        setdefault_not_found insert ["not_found"] => {},
        setdefault_read_coverage insert ["read_coverage"] => {},
    }
}

crate::native::inputs::assign! {
    Entry {
        set_ranges ["ranges"],
        set_redacted ["redacted"],
    }
    TaskData {
        set_consecutive ["consecutive"],
        set_last_key ["last_key"],
    }
}
