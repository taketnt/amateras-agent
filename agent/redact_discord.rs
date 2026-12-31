fn segment(s: &str) -> bool {
    s.bytes()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
}
pub fn matches(word: &str) -> bool {
    if let Some(t) = word.strip_prefix("mfa.") {
        return t.len() == 84 && segment(t);
    }
    let mut parts = word.split('.');
    let (Some(head), Some(stamp), Some(sig), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return false;
    };
    if !(23..=28).contains(&head.len())
        || !(6..=7).contains(&stamp.len())
        || sig.len() < 27
        || ![head, stamp, sig].into_iter().all(segment)
    {
        return false;
    }
    let mut value = head.replace('-', "+").replace('_', "/");
    while value.len() % 4 != 0 {
        value.push('=')
    }
    crate::gateway::hosted_room_attachments::decode_content_base64(&value)
        .is_ok_and(|d| (17..=20).contains(&d.len()) && d.iter().all(u8::is_ascii_digit))
}
