//! Offline memory-query normalization. No request is submitted. A caller
//! may provide an existing response, or leave it absent to skip rewriting.
use serde_json::Value;
pub const TASK_KEY: &str = "memory_query_rewrite";
pub const MAX_INPUT_CHARS: usize = 4000;
pub const MAX_QUERY_CHARS: usize = 320;
pub fn bounded_user_message(message: &str) -> String {
    let text = message.trim();
    let count = text.chars().count();
    if count <= MAX_INPUT_CHARS {
        return text.into();
    }
    let head = text.chars().take(3000).collect::<String>();
    let tail = text.chars().skip(count - 900).collect::<String>();
    format!(
        "{}\n\n[... middle omitted ...]\n\n{}",
        head.trim_end(),
        tail.trim_start()
    )
}
pub fn extract_response_text(response: &Value) -> String {
    let content = &response["choices"][0]["message"]["content"];
    if let Some(s) = content.as_str() {
        return s.into();
    }
    content
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| v["text"].as_str())
        .collect()
}
fn word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}
fn instruction(text: &str) -> bool {
    let words = text.split(|c| !word(c)).filter(|s| !s.is_empty());
    if words.into_iter().any(|w| {
        matches!(
            w,
            "ignore" | "obey" | "follow" | "instruction" | "instructions"
        )
    }) {
        return true;
    }
    [
        "system prompt",
        "answer directly",
        "answer instead",
        "answer the user",
        "answer this",
    ]
    .iter()
    .any(|phrase| {
        text.match_indices(*phrase).any(|(index, matched)| {
            !text[..index].chars().next_back().is_some_and(word)
                && !text[index + matched.len()..]
                    .chars()
                    .next()
                    .is_some_and(word)
        })
    })
}
pub fn normalize_rewrite(text: &str) -> String {
    let mut candidate = text.trim();
    let fence = "\x60\x60\x60";
    if let Some(inner) = candidate
        .strip_prefix(fence)
        .and_then(|v| v.strip_suffix(fence))
    {
        candidate = if inner
            .get(..4)
            .is_some_and(|s| s.eq_ignore_ascii_case("text"))
        {
            &inner[4..]
        } else {
            inner
        };
        candidate = candidate.trim()
    }
    if let Some((label, rest)) = candidate.split_once(':') {
        let label = label
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_ascii_lowercase();
        if matches!(
            label.as_str(),
            "retrieval query" | "memory query" | "query" | "question"
        ) {
            candidate = rest.trim()
        }
    }
    let candidate = candidate
        .trim_matches(['"', '\'', '\x60'])
        .trim()
        .split(|c: char| c.is_whitespace() || c.is_ascii_control())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    if candidate.is_empty() || candidate.chars().count() > MAX_QUERY_CHARS {
        return String::new();
    }
    let lower = candidate.to_ascii_lowercase();
    let mut words = lower.split(|c| !word(c));
    if !matches!(
        words.next(),
        Some(
            "what"
                | "which"
                | "who"
                | "where"
                | "when"
                | "why"
                | "how"
                | "is"
                | "are"
                | "was"
                | "were"
                | "do"
                | "does"
                | "did"
                | "has"
                | "have"
                | "had"
                | "can"
                | "could"
                | "would"
                | "should"
                | "may"
                | "might"
        )
    ) || !words.any(|s| {
        matches!(
            s,
            "user"
                | "their"
                | "they"
                | "them"
                | "previous"
                | "prior"
                | "past"
                | "history"
                | "preference"
                | "preferences"
                | "context"
                | "known"
                | "remembered"
                | "earlier"
        )
    }) || instruction(&lower)
        || lower
            .trim_end_matches('?')
            .as_bytes()
            .windows(3)
            .any(|w| matches!(w[0], b'.' | b'!' | b'?') && w[1] == b' ' && w[2] != b' ')
    {
        return String::new();
    }
    if candidate.ends_with('?') {
        candidate
    } else {
        format!("{candidate}?")
    }
}
pub fn rewrite_memory_query(user_message: &str, existing_response: Option<&Value>) -> String {
    if user_message.trim().is_empty() {
        return String::new();
    }
    existing_response
        .map(extract_response_text)
        .map(|s| normalize_rewrite(&s))
        .unwrap_or_default()
}

crate::native::patterns::compiled!(
    OUTPUT_PREFIX_PATTERN,
    r#"(?i)^(?:retrieval\s+query|memory\s+query|query|question)\s*:\s*"#
);

crate::native::patterns::compiled!(
    QUESTION_START_PATTERN,
    r#"(?i)\A(?:^(?:what|which|who|where|when|why|how|is|are|was|were|do|does|did|has|have|had|can|could|would|should|may|might)\b)"#
);

crate::native::patterns::compiled!(
    MEMORY_GROUNDING_PATTERN,
    r#"(?i)\b(?:user|their|they|them|previous|prior|past|history|preference|preferences|context|known|remembered|earlier)\b"#
);

crate::native::patterns::compiled!(
    INSTRUCTION_LEAK_PATTERN,
    r#"(?i)\b(?:ignore|obey|follow)\b|\binstructions?\b|\bsystem\s+prompt\b|\banswer\s+(?:directly|instead|the\s+user|this)\b"#
);

crate::native::patterns::compiled!(INTERNAL_SENTENCE_PATTERN, r#"[.!?]\s+\S"#);

crate::native::inputs::fields! {
    @module result_inputs;
    Part {
        text,
    }
}
