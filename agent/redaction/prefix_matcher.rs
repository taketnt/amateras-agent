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
pub fn last_char_class(pattern: &str) -> Option<&str> {
    let mut chars = pattern.char_indices().peekable();
    let mut last = None;
    while let Some((i, c)) = chars.next() {
        if c == '\\' {
            chars.next();
            continue;
        }
        if c != '[' {
            continue;
        }
        if matches!(chars.peek(), Some((_, '^'))) {
            chars.next();
        }
        if matches!(chars.peek(), Some((_, ']'))) {
            chars.next();
        }
        loop {
            let (j, next) = chars.next()?;
            if next == '\\' {
                chars.next();
            }
            if next == ']' {
                last = Some(&pattern[i..=j]);
                break;
            }
        }
    }
    last
}
pub fn trailing_guard(pattern: &str) -> &'static str {
    match last_char_class(pattern) {
        Some("[A-Za-z0-9]" | "[A-Z0-9]" | "[A-Za-z0-9+/]" | "[\\s.,]") => "(?![A-Za-z0-9])",
        Some("[A-Za-z0-9_]") => "(?![A-Za-z0-9_])",
        Some("[A-Za-z0-9-]" | "[A-Za-z0-9%+/=-]" | "[A-Za-z0-9\\-]") => "(?![A-Za-z0-9-])",
        _ => "(?![A-Za-z0-9_-])",
    }
}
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
