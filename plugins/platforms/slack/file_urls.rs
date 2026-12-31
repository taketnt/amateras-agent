//! Conservative file-route classification only. Check every redirect separately.
fn slack_path(url: &str) -> Option<&str> {
    if url.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return None;
    }
    let (scheme, rest) = url.split_once("://")?;
    if !scheme.eq_ignore_ascii_case("https") {
        return None;
    }
    let target = rest.split(['?', '#']).next()?;
    let (authority, path) = target.split_once('/').unwrap_or((target, ""));
    let host = authority.strip_suffix(":443").unwrap_or(authority);
    let host = host.strip_suffix('.').unwrap_or(host).to_ascii_lowercase();
    if !host.split('.').all(|label| {
        !label.is_empty()
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'-')
    }) {
        return None;
    }
    ["slack.com", "slack-files.com"]
        .iter()
        .any(|domain| {
            host == *domain
                || host
                    .strip_suffix(domain)
                    .is_some_and(|head| head.ends_with('.'))
        })
        .then_some(path)
}

fn decode_path(path: &str) -> Option<Vec<u8>> {
    let mut result = Vec::with_capacity(path.len());
    let mut bytes = path.bytes();
    while let Some(b) = bytes.next() {
        let c = if b == b'%' {
            let hi = char::from(bytes.next()?).to_digit(16)?;
            let lo = char::from(bytes.next()?).to_digit(16)?;
            (hi * 16 + lo) as u8
        } else {
            b
        };
        if c.is_ascii_control() || c == b'%' {
            return None;
        }
        result.push(c);
    }
    Some(result)
}
pub fn is_slack_file_url(url: &str) -> bool {
    let Some(path) = slack_path(url).and_then(decode_path) else {
        return false;
    };
    let mut parts = path
        .split(|b| matches!(*b, b'/' | b'\\'))
        .filter(|p| !p.is_empty());
    if !matches!(parts.next(), Some(b"files-pri" | b"files-tmb")) {
        return false;
    }
    let mut content = false;
    for part in parts {
        let segment = part.split(|b| *b == b';').next().unwrap_or_default();
        if matches!(segment, b"." | b"..") {
            return false;
        }
        content |= !segment.is_empty();
    }
    content
}

pub fn is_slack_signin_redirect(url: &str) -> bool {
    slack_path(url) == Some("")
}

pub fn suffix_host_suffixes(value: &str) -> bool {
    [".slack.com", ".slack-files.com"]
        .iter()
        .any(|part| value.ends_with(part))
}
