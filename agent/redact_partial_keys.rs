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
