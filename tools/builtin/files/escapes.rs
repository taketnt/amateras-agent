pub type Correction = Result<(String, String), &'static str>;
pub fn maybe_correct_backslash_doubling(old: &str, new: &str, content: &str) -> Correction {
    let original = || Ok((old.to_owned(), new.to_owned()));
    if !old.contains('\\') || content.contains(old) {
        return original();
    }
    let mut pending = false;
    let mut candidate = String::new();
    for c in old.chars() {
        if c == '\\' {
            pending = !pending;
            if !pending {
                candidate.push(c);
            }
        } else if pending {
            return original();
        } else {
            candidate.push(c);
        }
    }
    if pending || !content.contains(&candidate) {
        return original();
    }
    if new.contains('\\') {
        return Err("ambiguous backslash doubling in replacement");
    }
    Ok((candidate, new.into()))
}
pub fn maybe_correct_quote_escaping(old: &str, new: &str, content: &str) -> Correction {
    let original = || Ok((old.to_owned(), new.to_owned()));
    let quotes = ["\\'", "\\\""];
    if content.contains(old) || !quotes.iter().any(|q| old.contains(*q) && new.contains(*q)) {
        return original();
    }
    for q in quotes {
        if !old.contains(q) && !new.contains(q) {
            continue;
        }
        for s in [old, new] {
            let mut run = 0;
            for c in s.chars() {
                if c == '\\' {
                    run += 1;
                    continue;
                }
                if q.ends_with(c) && run != 1 {
                    return original();
                }
                run = 0;
            }
        }
    }
    let strip = |s: &str| s.replace("\\'", "'").replace("\\\"", "\"");
    let candidate = strip(old);
    if !content.contains(&candidate) {
        return original();
    }
    if quotes.iter().any(|q| new.contains(*q) && !old.contains(*q)) {
        return Err("unproven quote escape in replacement");
    }
    Ok((candidate, strip(new)))
}
pub fn maybe_correct_escape_drift(
    old: &str,
    new: &str,
    content: &str,
) -> Result<(String, String, Option<&'static str>), &'static str> {
    let (a, b) = maybe_correct_quote_escaping(old, new, content)?;
    if a != old {
        return Ok((a, b, Some("removed spurious quote escapes")));
    }
    let (a, b) = maybe_correct_backslash_doubling(old, new, content)?;
    let note = (a != old).then_some("halved doubled backslash runs in old_string");
    Ok((a, b, note))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn no_speculative_rewrite() {
        assert!(maybe_correct_backslash_doubling(r"a\\b", r"c\d", r"a\b").is_err());
        assert_eq!(
            maybe_correct_quote_escaping(r"\'x\'", r"\'y\'", "'x'")
                .unwrap()
                .1,
            "'y'"
        );
    }
}
