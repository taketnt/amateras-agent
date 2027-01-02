pub fn matches(word: &str) -> bool {
    let Some((head, tail)) = word.split_once('.') else {
        return false;
    };
    head.len() == 32
        && head
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
        && tail.len() >= 16
        && tail.bytes().all(|b| b.is_ascii_alphanumeric())
}

crate::native::pyre::pattern!(
    pub ZHIPU_API_KEY_RE,
    r"(?<![A-Za-z0-9_.-])([0-9a-f]{32}\.[A-Za-z0-9]{16,})(?![A-Za-z0-9_.-])"
);

#[test]
fn zhipu_key_needs_the_provider_shape() {
    let id = "0123456789abcdef".repeat(2);
    let key = format!("{id}.AbCdEfGh12345678");
    assert_eq!(
        ZHIPU_API_KEY_RE
            .search(&format!("k={key} x"))
            .unwrap()
            .group(1),
        Some(key.as_str())
    );
    assert!(ZHIPU_API_KEY_RE.search(&format!("{key}.bundle")).is_none());
    assert!(ZHIPU_API_KEY_RE.search(&format!("{id}.sqlite3")).is_none());
}
