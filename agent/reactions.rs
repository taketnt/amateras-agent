pub const VIBE: &str = "vibe";
fn word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}
fn phrase(text: &str, parts: &[&str]) -> bool {
    let mut rest = text;
    for part in parts {
        let Some(after) = rest.trim_start().strip_prefix(*part) else {
            return false;
        };
        rest = after;
    }
    !rest.starts_with(word)
}

pub fn detect_reaction(text: Option<&str>) -> Option<&'static str> {
    let text = text?;
    if text.contains("<3")
        || text
            .chars()
            .any(|c| "❤♥🥰😍😘💕💖💗💞💛💜💚💙💓💘💝🩷".contains(c))
    {
        return Some(VIBE);
    }
    let lower: String = text
        .chars()
        .map(|c| match c {
            'İ' | 'ı' => 'i',
            'ſ' => 's',
            'K' => 'k',
            _ => c.to_ascii_lowercase(),
        })
        .collect();
    let mut previous_word = false;
    for (i, c) in lower.char_indices() {
        let start = !previous_word && word(c);
        previous_word = word(c);
        if !start {
            continue;
        }
        let t = &lower[i..];
        if ["ily", "ilysm", "thanks", "thx", "tysm", "ty"]
            .iter()
            .any(|p| phrase(t, &[*p]))
            || phrase(t, &["good", "bot"])
            || phrase(t, &["thank", "you"])
            || phrase(t, &["thank", "u"])
        {
            return Some(VIBE);
        }
        for love in ["love", "luv"] {
            for you in ["you", "u", "ya"] {
                if phrase(t, &[love, you]) || phrase(t, &["i", love, you]) {
                    return Some(VIBE);
                }
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn directed_only() {
        for s in [
            "goodBOT!",
            "I\nLuv Ya",
            "thanku",
            "🩷",
            "x<333",
            "ILYSM",
            "THX!",
        ] {
            assert_eq!(detect_reaction(Some(s)), Some(VIBE), "{s}");
        }
        for s in [
            "great",
            "</3",
            "good bots",
            "typo",
            "_thanks",
            "愛ily",
            "love your dog",
            "",
        ] {
            assert_eq!(detect_reaction(Some(s)), None, "{s}");
        }
        assert_eq!(detect_reaction(None), None);
    }
}
