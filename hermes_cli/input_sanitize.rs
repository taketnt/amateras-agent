//! Normalize terminal paste markers before prompt persistence or submission.

fn whitespace(c: char) -> bool {
    c.is_whitespace() || matches!(c, '\u{1c}'..='\u{1f}')
}

fn strip_boundary(text: &str, marker: &str, opening: bool) -> String {
    let mut clean = String::with_capacity(text.len());
    let mut previous = 0;
    for (start, _) in text.match_indices(marker) {
        let end = start + marker.len();
        let at_boundary = if opening {
            text[..start]
                .chars()
                .next_back()
                .is_none_or(|c| whitespace(c) || ">:])".contains(c))
        } else {
            text[end..]
                .chars()
                .next()
                .is_none_or(|c| whitespace(c) || "<[():;.,!?".contains(c))
        };
        if at_boundary {
            clean.push_str(&text[previous..start]);
            previous = end;
        }
    }
    clean.push_str(&text[previous..]);
    clean
}

pub fn strip_leaked_bracketed_paste_wrappers(text: &str) -> String {
    let mut clean = text.to_string();
    for wrapper in ["\x1b[200~", "\x1b[201~", "^[[200~", "^[[201~"] {
        clean = clean.replace(wrapper, "");
    }
    for (marker, opening) in [
        ("[200~", true),
        ("[201~", false),
        ("00~", true),
        ("01~", false),
    ] {
        clean = strip_boundary(&clean, marker, opening);
    }
    clean
}

pub fn collapse_repeated_input_artifacts(text: &str, min_repeats: usize) -> &str {
    if text.is_empty() {
        return text;
    }
    let mut rest = text;
    let mut count = 0;
    while let Some(prefix) = rest.strip_suffix("~[[e") {
        count += 1;
        rest = prefix;
    }
    if count < min_repeats {
        return text;
    }
    rest.strip_suffix("[e")
        .or_else(|| rest.strip_suffix('['))
        .unwrap_or(rest)
}

pub fn sanitize_user_prompt_text(text: &str) -> String {
    let clean = strip_leaked_bracketed_paste_wrappers(text);
    collapse_repeated_input_artifacts(&clean, 4).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remove_wrappers_only_at_the_correct_boundaries() {
        for (raw, expected) in [
            ("\x1b[200~日本語\x1b[201~", "日本語"),
            ("x^[[200~y^[[201~z", "xyz"),
            (":[200~body[201~!", ":body!"),
            ("x00~abc01~y", "x00~abc01~y"),
            ("literal[200~tag[201~inside", "literal[200~tag[201~inside"),
            ("　00~x01~;", "　x;"),
            ("[200~[200~x", "[200~x"),
        ] {
            assert_eq!(sanitize_user_prompt_text(raw), expected);
        }
    }

    #[test]
    fn only_long_trailing_runs_are_collapsed() {
        let run = "~[[e".repeat(4);
        for partial in ["", "[", "[e"] {
            assert_eq!(
                sanitize_user_prompt_text(&format!("文{partial}{run}")),
                "文"
            );
        }
        let short = "~[[e".repeat(3);
        assert_eq!(sanitize_user_prompt_text(&short), short);
        assert_eq!(collapse_repeated_input_artifacts(&short, 3), "");
        let embedded = format!("{run}x");
        assert_eq!(sanitize_user_prompt_text(&embedded), embedded);
    }
}
