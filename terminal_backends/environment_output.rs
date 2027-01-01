//! Character-bounded head/tail capture. Only host-scrubbed output may enter the buffer.
use std::collections::VecDeque;
pub const SPILL_CAP_CHARS: usize = 5_000_000;
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutputCut {
    pub omitted: usize,
    pub total: usize,
    pub head_chars: usize,
    pub notice: String,
}
pub struct BoundedOutputCollector {
    limit: usize,
    head: Vec<char>,
    tail: VecDeque<char>,
    total: usize,
}
impl BoundedOutputCollector {
    pub fn new(limit: usize) -> Self {
        Self {
            limit,
            head: Vec::new(),
            tail: VecDeque::new(),
            total: 0,
        }
    }
    pub fn append(&mut self, scrubbed: &str) {
        let front = self.limit.div_ceil(2);
        for c in scrubbed.chars() {
            self.total = self.total.saturating_add(1);
            if self.head.len() < front {
                self.head.push(c);
            } else if self.limit > front {
                if self.tail.len() == self.limit - front {
                    self.tail.pop_front();
                }
                self.tail.push_back(c);
            }
        }
    }
    pub fn total_chars(&self) -> usize {
        self.total
    }
    pub fn buffered_chars(&self) -> usize {
        self.head.len() + self.tail.len()
    }
    pub fn render(&self, suffix: &str) -> (String, Option<OutputCut>) {
        let suffix_len = suffix.chars().count();
        let room = self.limit.saturating_sub(suffix_len);
        let suffix: String = suffix
            .chars()
            .skip(suffix_len.saturating_sub(self.limit))
            .collect();
        if self.total <= room {
            return (
                self.head
                    .iter()
                    .chain(self.tail.iter())
                    .copied()
                    .collect::<String>()
                    + &suffix,
                None,
            );
        }
        let mut notice = String::new();
        for _ in 0..8 {
            let omitted = self.total - room.saturating_sub(notice.len());
            let new = format!(
                "\n[... {omitted} of {} characters omitted ...]\n",
                self.total
            );
            if notice == new {
                break;
            }
            notice = new;
        }
        notice.truncate(room);
        let budget = room - notice.len();
        let front = budget.div_ceil(2).min(self.head.len());
        let back = budget - front;
        let mut output: String = self.head.iter().take(front).copied().collect();
        output.push_str(&notice);
        output.extend(
            self.head
                .iter()
                .chain(self.tail.iter())
                .skip(self.buffered_chars().saturating_sub(back))
                .copied(),
        );
        output.push_str(&suffix);
        (
            output,
            Some(OutputCut {
                notice,
                head_chars: front,
                total: self.total,
                omitted: self.total - budget,
            }),
        )
    }
}

pub const SPILL_MAX_AGE_S: usize = 7 * 86400;

crate::native::inputs::assign! {
    Result {
        set_control_lines ["control_lines"],
        set_cut ["cut"],
        set_full_output_path ["full_output_path"],
        set_output_total_chars ["output_total_chars"],
        set_raw_signals ["raw_signals"],
    }
}
