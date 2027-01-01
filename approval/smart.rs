//! Interpret an explicitly supplied review. No model is called from this module.
use super::tool_policy::Decision;
pub fn verdict_word(answer: &str) -> Option<&'static str> {
    let upper = answer.to_uppercase();
    let words: Vec<_> = upper
        .split(|c: char| !c.is_alphanumeric() && c != '_')
        .filter(|s| !s.is_empty())
        .collect();
    let mut verdicts = words
        .iter()
        .copied()
        .filter(|w| matches!(*w, "APPROVE" | "DENY" | "ESCALATE"));
    let word = verdicts.next()?;
    if verdicts.next().is_some() {
        return None;
    }
    let lines: Vec<_> = upper
        .lines()
        .filter(|s| !s.trim().is_empty())
        .map(|s| s.trim_matches(|c: char| c.is_whitespace() || "*_`~\"'!.,;:".contains(c)))
        .collect();
    if lines.first() != Some(&word) && lines.last() != Some(&word) {
        return None;
    }
    match word {
        "DENY" => Some("deny"),
        "ESCALATE" => Some("escalate"),
        "APPROVE"
            if !words.iter().any(|w| {
                matches!(
                    *w,
                    "IF" | "UNLESS"
                        | "BUT"
                        | "WAIT"
                        | "HOWEVER"
                        | "EXCEPT"
                        | "OTHERWISE"
                        | "ACTUALLY"
                        | "NO"
                        | "NOT"
                )
            }) =>
        {
            Some("approve")
        }
        _ => None,
    }
}
pub fn smart_verdict(command: &str, review: Option<&str>, policy: Decision) -> Decision {
    if policy == Decision::Deny {
        return policy;
    }
    let text: String = command
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect::<String>()
        .to_ascii_lowercase();
    if text.is_empty()
        || [
            "<command>",
            "</command>",
            "<|im_start|>",
            "<|im_end|>",
            "<|eot_id|>",
            "<|start_header_id|>",
        ]
        .iter()
        .any(|tag| text.contains(tag))
    {
        return Decision::Ask;
    }
    match review.and_then(verdict_word) {
        Some("deny") => Decision::Deny,
        Some("approve") => policy,
        _ => Decision::Ask,
    }
}

crate::hermes_cli::config::readers! {
    Config {
        extra_body,
        reasoning_effort,
    }
}

crate::native::inputs::required! {
    Lead {
        frame,
        time,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    ExtraBody {
        reasoning ["reasoning"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Config {
        extra_body,
        reasoning_effort,
    }
}
