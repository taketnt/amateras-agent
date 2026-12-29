use std::collections::{HashMap, HashSet};

pub const MIN_FRAGMENT_LENGTH: usize = 400;
pub const STOP_PATH_MIN_CHARS: usize = 16_000;
pub const REPETITION_LOOP_INTERRUPTED: &str =
    "[the reply degenerated into a repetition loop and was interrupted]";
const TAIL: usize = 4 * STOP_PATH_MIN_CHARS;
const WINDOW: usize = 60;

fn lines(text: &str) -> impl Iterator<Item = &str> {
    text.split([
        '\n', '\r', '\u{b}', '\u{c}', '\u{1c}', '\u{1d}', '\u{1e}', '\u{85}', '\u{2028}',
        '\u{2029}',
    ])
    .map(str::trim)
    .filter(|s| !s.is_empty())
}
pub fn is_repetition_dominated(text: &str) -> bool {
    let chars: Vec<char> = text.chars().collect();
    let n = chars.len();
    if n < MIN_FRAGMENT_LENGTH {
        return false;
    }
    let mut counts = HashMap::new();
    for line in lines(text) {
        *counts.entry(line).or_insert(0usize) += 1;
    }
    if counts
        .into_iter()
        .any(|(l, c)| c >= 5 && c * l.chars().count() >= n.div_ceil(2))
    {
        return true;
    }
    let needed = 5.max(n.div_ceil(2 * WINDOW));
    let mut windows = HashMap::new();
    for key in chars.windows(WINDOW) {
        let count = windows.entry(key).or_insert(0usize);
        *count += 1;
        if *count >= needed {
            return true;
        }
    }
    let max = n - WINDOW;
    let step = max.div_ceil(31).max(1);
    let mut rejected: Vec<(usize, usize, usize)> = Vec::new();
    for start in (0..max).step_by(step).chain(std::iter::once(max)) {
        let anchor = &chars[start..start + WINDOW];
        for (offset, _) in chars[start + 1..]
            .windows(WINDOW)
            .enumerate()
            .filter(|(_, key)| *key == anchor)
            .take(8)
        {
            let period = offset + 1;
            if rejected
                .iter()
                .any(|&(lo, hi, p)| lo <= start && start < hi && period % p == 0)
            {
                continue;
            }
            let mut left = start;
            while left > 0 && chars[left - 1] == chars[left - 1 + period] {
                left -= 1;
            }
            let mut right = start + WINDOW;
            while right + period < n && chars[right] == chars[right + period] {
                right += 1;
            }
            right += period;
            if right - left >= 5 * period && right - left >= n.div_ceil(2) {
                return true;
            }
            rejected.push((left, right, period));
        }
    }
    false
}
pub fn is_runaway_repetition(text: &str) -> bool {
    if !is_repetition_dominated(text) {
        return false;
    }
    let count = lines(text).count();
    count < 5 || lines(text).collect::<HashSet<_>>().len() <= count / 2
}
pub struct RunawayStreamWatch {
    chars: usize,
    next_check: usize,
    tail: String,
}
impl Default for RunawayStreamWatch {
    fn default() -> Self {
        Self {
            chars: 0,
            next_check: STOP_PATH_MIN_CHARS,
            tail: String::new(),
        }
    }
}
impl RunawayStreamWatch {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn feed(&mut self, text: &str) -> bool {
        if text.is_empty() {
            return false;
        }
        self.tail.push_str(text);
        self.chars = self.chars.saturating_add(text.chars().count());
        if self.chars < self.next_check {
            return false;
        }
        self.next_check = self.chars.saturating_add(self.chars.min(TAIL));
        if let Some((i, _)) = self.tail.char_indices().rev().nth(TAIL - 1) {
            self.tail = self.tail[i..].into();
        }
        is_runaway_repetition(&self.tail)
    }
}
