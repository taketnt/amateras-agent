#[derive(Default)]
pub struct Backoff {
    offered: Option<String>,
    misses: usize,
    skipped: usize,
}
pub fn taken(text: &str, offered: &str) -> bool {
    !offered.is_empty()
        && text
            .to_lowercase()
            .strip_prefix(&offered.to_lowercase())
            .is_some_and(|tail| tail.chars().next().is_none_or(|c| !c.is_alphanumeric()))
}
impl Backoff {
    pub fn publish(&mut self, s: &str) {
        self.offered = (!s.is_empty()).then(|| s.into())
    }
    pub fn score(&mut self, next_user_text: &str) {
        if let Some(guess) = self.offered.take() {
            if taken(next_user_text, &guess) {
                self.misses = 0;
                self.skipped = 0
            } else {
                self.misses = self.misses.saturating_add(1)
            }
        }
    }
    pub fn eligible(&mut self, platform: &str, interactive: bool, finite: bool) -> bool {
        if !interactive || finite || !matches!(platform, "cli" | "desktop" | "tui") {
            return false;
        }
        if self.misses < 20 {
            return true;
        }
        self.skipped = (self.skipped + 1) % 10;
        self.skipped == 0
    }
}

crate::hermes_cli::config::readers! {
    LoadConfigReadonly {
        display_prompt_suggestions ["display", "prompt_suggestions"] => true,
    }
}

pub fn matches_no_answer(value: &str) -> bool {
    matches!(value, "none" | "no suggestion" | "nothing" | "n/a")
}

crate::native::patterns::compiled!(
    LABEL_PATTERN,
    r#"(?i)^(?:suggestion|prediction|next|user|me)\s*:\s*"#
);

crate::native::inputs::fields! {
    Message {
        content,
    }
    Usage {
        cache_read_tokens || 0,
        cache_write_tokens || 0,
        output_tokens || 0,
    }
}

pub const TIMEOUT_SECONDS: f64 = 15.0;
pub const MAX_CHARS: usize = 120;
pub const MAX_WORDS: usize = 14;
pub const MAX_UNCACHED_TAIL_TOKENS: usize = 8000;
pub const BACKOFF_AFTER: usize = 20;
pub const BACKOFF_EVERY: usize = 10;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Last {
        role,
        tool_calls,
    }
}

crate::native::inputs::checks! {
    Last {
        role_is_not_assistant ["role"] ne => "assistant",
    }
}
