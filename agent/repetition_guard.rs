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
    .map(|line| line.trim_matches(crate::utils::text::whitespace))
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
    pub(super) fn tail(&self) -> &str {
        &self.tail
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

#[cfg(test)]
mod repetition_tests {
    use super::*;

    #[test]
    fn unicode_thresholds_and_bounded_tail() {
        let mut watch = RunawayStreamWatch::new();
        assert!(!watch.feed(&"字".repeat(STOP_PATH_MIN_CHARS - 1)));
        assert!(!watch.feed(""));
        assert!(watch.feed("字"));
        assert_eq!(watch.next_check, 32000);
        assert!(!watch.feed(&"字".repeat(15999)));
        assert!(watch.feed("字"));
        assert_eq!(watch.next_check, 64000);
        assert!(watch.feed(&"字".repeat(32000)));
        assert!(watch.feed(&"字".repeat(TAIL)));
        assert_eq!(watch.next_check, 192000);
        assert_eq!(watch.tail().chars().count(), TAIL);
    }

    #[test]
    fn distinct_batch_rows_survive_until_a_late_loop_dominates() {
        use std::fmt::Write;
        let mut batch = String::new();
        let prefix = "common template ".repeat(6);
        for i in 0..200 {
            writeln!(batch, "{prefix} {i:04}").unwrap();
        }
        assert!(is_repetition_dominated(&batch));
        assert!(!is_runaway_repetition(&batch));
        let mut watch = RunawayStreamWatch::new();
        assert!(!watch.feed(&batch));
        assert!(watch.feed(&"a".repeat(TAIL)));
    }

    #[test]
    fn normalized_lines_and_fragment_threshold() {
        assert!(!is_repetition_dominated(&"a".repeat(399)));
        assert!(is_repetition_dominated(&"a".repeat(400)));
        let repeated = format!("{}\u{1f}\u{2028}", "abc".repeat(30)).repeat(5);
        assert!(is_runaway_repetition(&repeated));
        assert!(is_runaway_repetition(&format!("{}1\n2\n3\n", repeated)));
        assert!(!is_runaway_repetition(&format!("{}1\n2\n3\n4\n", repeated)));
    }

    #[test]
    fn long_period_needs_five_complete_copies() {
        let unit: String = (0..240)
            .map(|i| char::from_u32(0x4e00 + i).unwrap())
            .collect();
        assert!(!is_repetition_dominated(&unit.repeat(4)));
        assert!(is_repetition_dominated(&unit.repeat(5)));
    }

    #[test]
    fn interrupted_checkpoint_does_not_replay_loop() {
        let mut rows = Vec::new();
        let answer = crate::agent::turn_api_call::handle_api_interrupt(
            &mut rows,
            &"retry".repeat(120),
            3.,
            |saved| {
                assert_eq!(saved[0]["content"], "");
                assert_eq!(saved[0]["display_metadata"]["hidden"], true);
                assert!(saved[0].get("api_content").is_none());
            },
        );
        assert_eq!(answer, REPETITION_LOOP_INTERRUPTED);
    }
}
