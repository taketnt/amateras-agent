//! Minimum lengths and mandatory literal starts. Broader matches are intentional.
pub const BUILTIN_PREFIXES: &[(&str, usize)] = &[
    ("sk-", 10),
    ("ctx7sk-", 10),
    ("ghp_", 10),
    ("github_pat_", 10),
    ("gho_", 10),
    ("ghu_", 10),
    ("ghs_", 10),
    ("ghr_", 10),
    ("xapp-", 10),
    ("xoxd-", 10),
    ("xox", 10),
    ("AIza", 30),
    ("GOCSPX-", 8),
    ("ya29.", 20),
    ("AQ.", 40),
    ("1//0", 20),
    ("pplx-", 10),
    ("fal_", 10),
    ("fc-", 10),
    ("bb_live_", 10),
    ("gAAAA", 20),
    ("AKIA", 16),
    ("sk_live_", 10),
    ("sk_test_", 10),
    ("rk_live_", 10),
    ("SG.", 22),
    ("hf_", 10),
    ("r8_", 10),
    ("npm_", 10),
    ("pypi-", 10),
    ("dop_v1_", 10),
    ("doo_v1_", 10),
    ("am_", 20),
    ("sk_", 10),
    ("tvly-", 10),
    ("exa_", 10),
    ("gsk_", 10),
    ("syt_", 10),
    ("retaindb_", 10),
    ("hsk-", 10),
    ("mem0_", 10),
    ("brv_", 10),
    ("xai-", 30),
    ("ntn_", 10),
    ("fw-", 30),
    ("fw_", 30),
    ("fpk_", 30),
    ("glpat-", 10),
    ("gloas-", 10),
    ("gldt-", 10),
    ("glrt-", 10),
    ("glrtr-", 10),
    ("glcbt-", 10),
    ("glptt-", 10),
    ("glft-", 10),
    ("glimt-", 10),
    ("glagent-", 10),
    ("glsoat-", 10),
    ("glffct-", 10),
    ("glwt-", 10),
    ("GR1348941", 10),
    ("glsa_", 10),
    ("glc_eyJ", 29),
    ("pk-lf-", 8),
];
/// Plugins supply literal prefixes, never unevaluated regular expressions.
pub fn mask_prefixes(text: &str, plugin_prefixes: &[&str]) -> Result<String, &'static str> {
    if plugin_prefixes.iter().any(|s| {
        s.is_empty()
            || !s
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b".-_/:".contains(&c))
    }) {
        return Err("unsupported plugin prefix");
    }
    let mut output = String::new();
    for item in text.split_inclusive(char::is_whitespace) {
        let token = item.trim_end();
        let risk = plugin_prefixes.iter().any(|p| token.contains(*p))
            || BUILTIN_PREFIXES.iter().any(|(p, n)| {
                token
                    .find(*p)
                    .is_some_and(|i| token[i + p.len()..].chars().take(*n).count() == *n)
            });
        if risk {
            output.push_str("***");
            output.push_str(&item[token.len()..]);
        } else {
            output.push_str(item)
        }
    }
    Ok(output)
}
#[test]
fn glued_and_unknown() {
    assert_eq!(
        mask_prefixes("a x-ghp_1234567890-end", &[]).unwrap(),
        "a ***"
    );
    assert!(mask_prefixes("value", &["arbitrary.*"]).is_err());
    assert_eq!(trailing_guard("ghp_[A-Za-z0-9]{10,}"), "(?![A-Za-z0-9])");
}

use crate::native::pyre::{self, Pattern};

/// Text of the last `[...]` class in `pattern` (escape-aware), or None.
fn last_char_class(pattern: &str) -> Option<String> {
    let p: Vec<char> = pattern.chars().collect();
    let mut last = None;
    let mut i = 0;
    while i < p.len() {
        if p[i] == '\\' {
            i += 2;
            continue;
        }
        if p[i] == '[' {
            let mut j = i + 1;
            if p.get(j) == Some(&'^') {
                j += 1;
            }
            if p.get(j) == Some(&']') {
                j += 1; // a leading "]" is literal
            }
            while j < p.len() && p[j] != ']' {
                j += if p[j] == '\\' { 2 } else { 1 };
            }
            last = Some(p[i..(j + 1).min(p.len())].iter().collect());
            i = j + 1;
            continue;
        }
        i += 1;
    }
    last
}

/// Lookahead ending `pattern`: a following alphanumeric always blocks, `_`/`-` only when the
/// pattern's body class admits them.
fn trailing_guard(pattern: &str) -> String {
    let seps = last_char_class(pattern).and_then(|class| {
        let class = Pattern::new(&class, pyre::NONE).ok()?;
        Some(
            ["_", "-"]
                .into_iter()
                .filter(|c| class.is_full(c))
                .collect::<String>(),
        )
    });
    match seps {
        None => r"(?![A-Za-z0-9_-])".into(),
        Some(seps) => format!("(?![A-Za-z0-9{seps}])"),
    }
}

pub fn compile_prefix_matcher(patterns: &[String]) -> Pattern {
    let body: Vec<String> = patterns
        .iter()
        .map(|p| format!("(?:{p}){}", trailing_guard(p)))
        .collect();
    Pattern::compile(
        &format!("(?<![A-Za-z0-9_-])({})", body.join("|")),
        pyre::NONE,
    )
}

/// The prefix matcher for the masking pass, also admitting a key glued to an identifier by `-`/`_`.
/// Branches are grouped by their literal first character, in first-seen order.
pub fn compile_prefix_sub_matcher(patterns: &[String]) -> Pattern {
    let mut by_first: Vec<(char, Vec<String>)> = Vec::new();
    for pattern in patterns {
        let Some(first) = pattern.chars().next() else {
            continue;
        };
        let rest = format!(
            "(?:{}){}",
            &pattern[first.len_utf8()..],
            trailing_guard(pattern)
        );
        match by_first.iter_mut().find(|(c, _)| *c == first) {
            Some((_, branches)) => branches.push(rest),
            None => by_first.push((first, vec![rest])),
        }
    }
    let body: Vec<String> = by_first
        .iter()
        .map(|(c, rest)| format!("{}(?:{})", pyre::escape(&c.to_string()), rest.join("|")))
        .collect();
    Pattern::compile(&format!("(?<![A-Za-z0-9])({})", body.join("|")), pyre::NONE)
}

#[cfg(test)]
mod upstream_matcher_tests {
    use super::*;

    #[test]
    fn guards_follow_the_body_class() {
        assert_eq!(
            last_char_class(r"ghp_[A-Za-z0-9]{10,}").as_deref(),
            Some("[A-Za-z0-9]")
        );
        assert_eq!(last_char_class(r"a\[b"), None);
        assert_eq!(last_char_class(r"x[]a]y[^-]"), Some("[^-]".into()));
        assert_eq!(trailing_guard(r"ghp_[A-Za-z0-9]{10,}"), "(?![A-Za-z0-9])");
        assert_eq!(
            trailing_guard(r"fal_[A-Za-z0-9_-]{10,}"),
            "(?![A-Za-z0-9_-])"
        );
        assert_eq!(trailing_guard("AKIA"), "(?![A-Za-z0-9_-])");
        let patterns = [
            r"ghp_[A-Za-z0-9]{10,}".to_owned(),
            r"gho_[A-Za-z0-9]{10,}".to_owned(),
        ];
        let scan = compile_prefix_matcher(&patterns);
        let token = "ghp_abcdefghij";
        assert_eq!(
            scan.search(&format!("{token}_x")).unwrap().group(1),
            Some(token)
        );
        assert!(scan.search(&format!("x-{token}")).is_none());
        let sub = compile_prefix_sub_matcher(&patterns);
        assert_eq!(
            sub.search(&format!("x-{token}")).unwrap().group(1),
            Some(token)
        );
        assert!(sub.search(&format!("a{token}")).is_none());
        assert!(sub.source().starts_with(r"(?<![A-Za-z0-9])(g(?:"));
    }
}
