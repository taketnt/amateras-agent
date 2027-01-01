//! Distinguish an Enter key embedded in a paste from a scripted single-line submission.
use std::time::Duration;

pub const RAPID_INPUT_ENTER_WINDOW: Duration = Duration::from_millis(50);
pub const BURST_END_QUIET: Duration = Duration::from_millis(250);

#[derive(Debug, PartialEq, Eq)]
pub enum Action {
    Normal,
    Newline,
    Hold { generation: u64, delay: Duration },
}

#[derive(Default)]
pub struct Burst {
    last_change: Option<Duration>,
    pasted: Option<Duration>,
    held: Option<(u64, String, usize)>,
    generation: u64,
}

impl Burst {
    fn recent_paste(&self, now: Duration) -> bool {
        self.pasted
            .is_some_and(|at| now.saturating_sub(at) < BURST_END_QUIET)
    }

    pub fn note_text_change(&mut self, now: Duration) {
        if self.held.take().is_some() || self.recent_paste(now) {
            self.pasted = Some(now);
        }
        self.last_change = Some(now);
    }

    /// Cursor offsets are UTF-8 byte offsets.
    pub fn enter(
        &mut self,
        now: Duration,
        text: &mut String,
        cursor: &mut usize,
        can_wait: bool,
        queued: bool,
    ) -> Action {
        let Some(at) = self.last_change else {
            return Action::Normal;
        };
        let since = now.saturating_sub(at);
        let rapid = since < RAPID_INPUT_ENTER_WINDOW;
        let pasted = self.recent_paste(now);
        let split = can_wait && since < BURST_END_QUIET && (queued || pasted);
        if (!rapid && !split) || !text.is_char_boundary(*cursor) {
            return Action::Normal;
        }
        self.pasted = Some(now);
        text.insert(*cursor, '\n');
        *cursor += 1;
        self.note_text_change(now);
        if !can_wait || queued || (rapid && pasted) {
            return Action::Newline;
        }
        self.generation = self.generation.wrapping_add(1);
        self.held = Some((self.generation, text.clone(), *cursor));
        Action::Hold {
            generation: self.generation,
            delay: BURST_END_QUIET,
        }
    }

    /// A true result asks the event loop to submit the original document once.
    pub fn settle(
        &mut self,
        generation: u64,
        text: &mut String,
        cursor: &mut usize,
        running: bool,
    ) -> bool {
        if self.held.as_ref().is_none_or(|h| h.0 != generation) {
            return false;
        }
        let Some((_, snapshot, position)) = self.held.take() else {
            return false;
        };
        if !running || snapshot != *text || position != *cursor {
            return false;
        }
        *cursor -= 1;
        text.remove(*cursor);
        true
    }
}

pub const RAPID_INPUT_ENTER_WINDOW_S: f64 = 0.05;
pub const BURST_END_QUIET_S: f64 = 0.25;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settle_once_in_the_middle_of_wide_text() {
        let mut state = Burst::default();
        let mut text = String::from("東京");
        let mut cursor = 3;
        state.note_text_change(Duration::ZERO);
        let action = state.enter(
            Duration::from_millis(10),
            &mut text,
            &mut cursor,
            true,
            false,
        );
        let Action::Hold { generation, .. } = action else {
            panic!()
        };
        assert_eq!(text, "東\n京");
        assert!(state.settle(generation, &mut text, &mut cursor, true));
        assert!(!state.settle(generation, &mut text, &mut cursor, true));
        assert_eq!((text.as_str(), cursor), ("東京", 3));
    }

    #[test]
    fn queued_paste_does_not_submit() {
        let mut state = Burst::default();
        state.note_text_change(Duration::ZERO);
        let mut text = String::new();
        let mut cursor = 0;
        assert_eq!(
            state.enter(Duration::ZERO, &mut text, &mut cursor, true, true),
            Action::Newline
        );
        assert_eq!(text, "\n");
    }
}
