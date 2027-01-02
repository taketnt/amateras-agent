fn armor(line: &str, side: &str) -> bool {
    let line = line.trim();
    line.starts_with(side) && line.contains("PRIVATE KEY-----")
}
fn fragment(line: &str) -> bool {
    let s = line.trim();
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"+/=".contains(&b))
}
pub fn mask(text: &str) -> String {
    if !text.contains("PRIVATE KEY-----") {
        return text.into();
    }
    let mut rows: Vec<_> = text.split('\n').map(Some).collect();
    for i in 0..rows.len() {
        let Some(row) = rows[i] else { continue };
        if armor(row, "-----BEGIN ") {
            rows[i] = Some("[REDACTED PRIVATE KEY]");
            let end = rows[i + 1..]
                .iter()
                .position(|line| line.is_some_and(|s| armor(s, "-----END ")))
                .map_or(rows.len(), |j| i + j + 2);
            rows[i + 1..end].fill(None)
        } else if armor(row, "-----END ") {
            rows[i] = Some("[REDACTED PRIVATE KEY]");
            for prior in rows[..i].iter_mut().rev() {
                if !prior.is_some_and(fragment) {
                    break;
                }
                *prior = None
            }
        }
    }
    rows.into_iter().flatten().collect::<Vec<_>>().join("\n")
}

use crate::native::pyre::pattern;
pattern!(
    PRIVATE_KEY_ARMOR_RE,
    r"-----(BEGIN|END)[A-Z ]*PRIVATE KEY-----"
);
// A pure-hex line is a digest in docs, not key material: a base64 body line is never all hex.
pattern!(
    PEM_BODY_LINE_RE,
    r"[ \t]*(?![0-9A-Fa-f]+[ \t]*$)[A-Za-z0-9+/=]{16,}[ \t]*"
);
pattern!(
    PEM_TRAILER_RE,
    r"[ \t]*(?:[A-Za-z0-9+/]{1,15}={0,2}|==?)[ \t]*"
);

/// Mask the base64 body run next to a lone BEGIN (forward) or END (backward) armor line.
pub fn redact_partial_private_keys(text: &str) -> String {
    let mut lines: Vec<String> = text.split('\n').map(str::to_owned).collect();
    let mut drop = std::collections::BTreeSet::new();
    let bare = |line: &str| line.trim_end_matches('\r').to_owned();
    let count = lines.len() as isize;
    for i in 0..lines.len() {
        let Some(m) = PRIVATE_KEY_ARMOR_RE.search(&lines[i]) else {
            continue;
        };
        let step: isize = if m.group(1) == Some("BEGIN") { 1 } else { -1 };
        let i = i as isize;
        let mut j = i + step;
        let at = |k: isize, lines: &[String]| bare(&lines[k as usize]);
        if step < 0
            && j > 0
            && PEM_TRAILER_RE.is_full(&at(j, &lines))
            && PEM_BODY_LINE_RE.is_full(&at(j - 1, &lines))
        {
            drop.insert(j);
            j -= 1;
        }
        while 0 <= j && j < count && !drop.contains(&j) && PEM_BODY_LINE_RE.is_full(&at(j, &lines))
        {
            drop.insert(j);
            j += step;
        }
        // Forward, only a padded line: an unpadded short word after the run is output.
        if step > 0
            && i + 1 < j
            && j < count
            && PEM_TRAILER_RE.is_full(&at(j, &lines))
            && lines[j as usize]
                .trim_end_matches(crate::utils::text::whitespace)
                .ends_with('=')
        {
            drop.insert(j);
        }
        if j != i + step {
            lines[i as usize] = "[REDACTED PRIVATE KEY]".into();
        }
    }
    if drop.is_empty() {
        return text.to_owned();
    }
    lines
        .into_iter()
        .enumerate()
        .filter(|(k, _)| !drop.contains(&(*k as isize)))
        .map(|(_, line)| line)
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod upstream_partial_tests {
    use super::*;

    #[test]
    fn head_and_tail_prints_lose_their_body_lines() {
        let body = "MIIEvQIBADANBgkqhkiG9w0BAQEFAASC";
        let head = format!("-----BEGIN PRIVATE KEY-----\n{body}\r\n{body}\nQFBgc=\necho $?");
        assert_eq!(
            redact_partial_private_keys(&head),
            "[REDACTED PRIVATE KEY]\necho $?"
        );
        let tail = format!("log\n{body}\nQFBgc=\n-----END OPENSSH PRIVATE KEY-----");
        assert_eq!(
            redact_partial_private_keys(&tail),
            "log\n[REDACTED PRIVATE KEY]"
        );
        // A digest line and an unpadded word after the run stay.
        let digest = "-----BEGIN PRIVATE KEY-----\n0123456789abcdef0123\ndone";
        assert_eq!(redact_partial_private_keys(digest), digest);
        let short = format!("-----BEGIN RSA PRIVATE KEY-----\n{body}\ndone");
        assert_eq!(
            redact_partial_private_keys(&short),
            "[REDACTED PRIVATE KEY]\ndone"
        );
    }
}
