//! Per-model floors only for callers without an explicit timeout override.
const FLOORS: &[(u32, &[&str])] = &[
    (
        600,
        &[
            "nemotron-3-ultra",
            "nemotron-3-super",
            "nemotron-3.5-super-vl",
            "deepseek-r1",
            "deepseek-reasoner",
            "deepseek-flash",
            "deepseek-v4-flash",
            "deepseek-v4.1-flash",
            "deepseek-v4-pro",
            "o1",
            "o1-mini",
            "o1-pro",
            "o1-preview",
            "o3",
            "o3-pro",
            "gpt-5.6",
            "gpt-6",
            "claude-fable",
            "claude-mythos",
            "gemini-4",
            "gemini-helium",
        ],
    ),
    (
        300,
        &[
            "nemotron-3-nano",
            "nemotron-3.5-lightning",
            "qwq-32b",
            "o3-mini",
            "o4-mini",
            "grok-4-fast-reasoning",
            "grok-4.20-reasoning",
            "grok-4.5",
            "grok-4.6",
            "ox-alpha",
            "x-preview-f-free",
            "inkling",
            "minimax-m2",
        ],
    ),
    (240, &["claude-opus-4", "claude-opus-5"]),
    (
        180,
        &[
            "qwen3",
            "claude-sonnet-5",
            "claude-sonnet-4.5",
            "claude-sonnet-4.6",
            "grok-4-fast-non-reasoning",
        ],
    ),
];

pub fn get_reasoning_stale_timeout_floor(model: &str) -> Option<f64> {
    let name = model.trim().rsplit('/').next()?.to_lowercase();
    let mut best = None;
    let mut longest = 0;
    for &(floor, slugs) in FLOORS {
        for &slug in slugs {
            if slug.len() > longest
                && name
                    .strip_prefix(slug)
                    .is_some_and(|tail| tail.is_empty() || tail.starts_with(['-', '.', '_', ':']))
            {
                longest = slug.len();
                best = Some(floor as f64);
            }
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn longest_with_boundaries() {
        assert_eq!(
            get_reasoning_stale_timeout_floor(" router/OPENAI/O3-Mini:free "),
            Some(300.)
        );
        assert_eq!(get_reasoning_stale_timeout_floor("o3"), Some(600.));
        assert_eq!(get_reasoning_stale_timeout_floor("other-qwen3"), None);
        assert_eq!(get_reasoning_stale_timeout_floor("gpt-60"), None);
        assert_eq!(get_reasoning_stale_timeout_floor("gpt-5.5"), None);
    }
}
