//! Resolve explicit Slack references without directory lookups.
use crate::gateway::platforms::send_targets::StandaloneSendPolicy;

pub fn standalone_send() -> StandaloneSendPolicy {
    StandaloneSendPolicy {
        label: "Slack",
        media: true,
        captionable: true,
        empty_list_between_chunks: true,
        ..Default::default()
    }
}
fn valid_id(id: &str, prefixes: &str) -> bool {
    id.len() >= 9
        && prefixes.as_bytes().contains(&id.as_bytes()[0])
        && id
            .bytes()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
}

/// Returns a conversation id (or a user lookup key) and an optional thread.
pub fn parse_send_target(reference: &str) -> Option<(String, Option<&str>)> {
    let s = reference.trim();
    if let Some((channel, thread)) = s.split_once(':') {
        if valid_id(channel, "CGD")
            && !thread.is_empty()
            && !thread.contains(':')
            && !thread.contains(char::is_whitespace)
        {
            return Some((channel.into(), Some(thread)));
        }
    }
    if valid_id(s, "CGD") {
        return Some((s.into(), None));
    }
    if let Some(name) = s.strip_prefix('@') {
        return ((1..=80).contains(&name.len())
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)))
        .then(|| (format!("user_name:{name}"), None));
    }
    let id = if let Some(mention) = s.strip_prefix("<@") {
        let inner = mention.strip_suffix('>')?;
        if inner.contains('>') {
            return None;
        }
        match inner.split_once('|') {
            Some((_, "")) => return None,
            Some((id, _)) => id,
            None => inner,
        }
    } else {
        s
    };
    valid_id(id, "U").then(|| (format!("user:{id}"), None))
}
