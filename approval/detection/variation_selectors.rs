//! Detect Unicode variation selectors outside ordinary emoji and keycap sequences.
fn emoji(c: char) -> bool {
    matches!(c as u32,0xa9|0xae|0x203c|0x2049|0x2122|0x2139|0x2194..=0x2199|0x21a9|0x21aa|
        0x231a|0x231b|0x2328|0x23cf|0x23e9..=0x23f3|0x23f8..=0x23fa|0x24c2|0x25aa|0x25ab|
        0x25b6|0x25c0|0x25fb..=0x25fe|0x2934|0x2935|0x2b05..=0x2b07|0x2b1b|0x2b1c|0x2b50|
        0x2b55|0x3030|0x303d|0x3297|0x3299|0x1f000..=0x1faff|0x2600..=0x27bf)
}
pub fn hidden_variation_selectors(text: &str) -> Vec<usize> {
    let mut prev = None;
    let mut found = Vec::new();
    let mut chars = text.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        let keycap = matches!(prev, Some('0'..='9' | '#' | '*'))
            && c == '\u{fe0f}'
            && chars.peek().is_some_and(|&(_, n)| n == '\u{20e3}');
        if matches!(c as u32,0xfe00..=0xfe0f|0xe0100..=0xe01ef)
            && !prev.is_some_and(emoji)
            && !keycap
        {
            found.push(i);
        }
        prev = Some(c);
    }
    found
}
