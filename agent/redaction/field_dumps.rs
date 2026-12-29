use super::gates::{fold, FIELD_KEY_LITERALS};
pub fn secret_key(key: &str) -> bool {
    let clean: String = fold(key).chars().filter(|c| c.is_alphanumeric()).collect();
    FIELD_KEY_LITERALS.iter().any(|word| clean.contains(*word))
}
/// Typed field dumps are record oriented. Never expose the unparsed remainder of a sensitive line.
pub fn redact_labelled_fields(text: &str) -> Result<String, &'static str> {
    let mut out = String::new();
    for line in text.split_inclusive('\n') {
        let body = line.trim_end_matches(['\r', '\n']);
        let Some((key, value)) = body.split_once(':') else {
            if fold(body).contains("field ") && secret_key(body) {
                return Err("malformed secret field");
            }
            out.push_str(line);
            continue;
        };
        if !fold(body).split_whitespace().any(|w| w == "field") || !secret_key(body) {
            out.push_str(line);
            continue;
        }
        if !secret_key(key) || !fold(key).contains("field") {
            return Err("ambiguous field label");
        }
        let val = value.trim_start();
        let val = if val.starts_with(['\'', '"']) {
            val
        } else {
            val.split_once('=').map_or(val, |(_, v)| v.trim_start())
        };
        if val.is_empty() || val.starts_with(['|', '>']) {
            return Err("ambiguous multiline secret field");
        }
        if let Some(q) = val.chars().next().filter(|c| matches!(*c, '\'' | '"')) {
            if val.len() < 2 || !val.trim_end().ends_with(q) {
                return Err("unterminated secret field");
            }
        }
        out.push_str(key);
        out.push_str(": ***");
        out.push_str(&line[body.len()..]);
    }
    Ok(out)
}
#[test]
fn dump() {
    assert_eq!(
        redact_labelled_fields("db field password: CONCEALED = \"sample\"\n").unwrap(),
        "db field password: ***\n"
    );
    assert!(redact_labelled_fields("field token: \"partial").is_err());
}
