#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Stored(Option<u64>),
    Throttled(Option<u64>),
    Rejected,
    Failed,
    Refused,
}
fn seconds(s: Option<&str>) -> Option<u64> {
    let s = s?.trim();
    if !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse().ok().filter(|n| *n > 0)
}
pub fn classify(status: Option<u16>, interval: Option<&str>, retry_after: Option<&str>) -> Outcome {
    match status {
        Some(200..=299) => Outcome::Stored(seconds(interval)),
        Some(429 | 503) => Outcome::Throttled(seconds(retry_after)),
        Some(401 | 403) => Outcome::Rejected,
        None | Some(500..) => Outcome::Failed,
        _ => Outcome::Refused,
    }
}
