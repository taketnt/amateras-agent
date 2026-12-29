//! Show all active gateways before requesting confirmation.
use std::path::Path;

pub(super) fn refusal_lines(replies: &[(&Path, Vec<String>)]) -> Vec<String> {
    replies
        .iter()
        .flat_map(|(_, lines)| lines.iter().cloned())
        .collect()
}
