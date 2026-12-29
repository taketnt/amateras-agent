//! Local state for explicitly approved voice tasks. No model or tool dispatch.
pub fn spoken_reply(plain_text: &str) -> String {
    let spoken = plain_text.split_whitespace().collect::<Vec<_>>().join(" ");
    if spoken.split_whitespace().count() <= 90 {
        return spoken;
    }
    let sentences: Vec<_> = spoken
        .split_inclusive(['.', '?', '!'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    let mut kept = Vec::<String>::new();
    let mut count = 0;
    for s in &sentences {
        let n = s.split_whitespace().count();
        if count + n > 60 {
            if kept.is_empty() {
                let initial = s.split_whitespace().take(60).collect::<Vec<_>>().join(" ");
                kept.push(format!("{}…", initial.trim_end_matches([',', ';', ':'])));
            }
            break;
        }
        count += n;
        kept.push(s.to_string());
    }
    kept.push("The full answer is in the chat.".into());
    if let Some(question) = sentences.last().filter(|s| s.ends_with('?')) {
        if !kept.iter().any(|s| s == *question) {
            kept.push(question.to_string());
        }
    }
    kept.join(" ")
}
#[derive(Default)]
pub struct LiveDelegationController {
    texts: Vec<String>,
    started: bool,
    cancelled: bool,
    updated: u64,
}
impl LiveDelegationController {
    pub fn consult_active(&self) -> bool {
        !self.texts.is_empty() && !self.cancelled
    }
    pub fn reset(&mut self) {
        *self = Self::default();
    }
    pub fn drop_stale_task(&mut self, now: u64, busy: bool, empty: bool) {
        if !busy && empty && now.saturating_sub(self.updated) >= 30 {
            self.reset();
        }
    }
    pub fn record_approved(&mut self, operation: &str, text: &str, now: u64) -> bool {
        let text = text.trim();
        match operation {
            "ask_amateras" if self.texts.is_empty() && !text.is_empty() => {
                self.texts.push(text.into())
            }
            "steer_amateras" if self.consult_active() && !text.is_empty() => {
                self.texts.push(text.into())
            }
            "cancel_amateras" if self.consult_active() => {
                if self.started {
                    self.cancelled = true;
                } else {
                    self.reset();
                }
            }
            _ => return false,
        }
        self.updated = now;
        true
    }
    pub fn owns_turn(&self, message: &str) -> bool {
        self.texts
            .iter()
            .any(|t| t == message || message.lines().any(|line| line.trim() == t))
    }
    pub fn claim_turn(&mut self, message: &str) -> bool {
        if !self.owns_turn(message) {
            return false;
        }
        self.started = true;
        true
    }
    pub fn on_turn_complete(
        &mut self,
        message: &str,
        plain_response: &str,
        interrupted: bool,
    ) -> Option<String> {
        if !self.owns_turn(message) || interrupted && !self.cancelled {
            return None;
        }
        let cancelled = self.cancelled;
        self.reset();
        if cancelled {
            return Some(String::new());
        }
        let spoken = spoken_reply(plain_response);
        Some(if spoken.is_empty() {
            "That's done.".into()
        } else {
            spoken
        })
    }
}
