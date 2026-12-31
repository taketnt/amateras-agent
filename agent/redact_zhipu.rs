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
