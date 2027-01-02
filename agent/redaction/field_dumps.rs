use super::gates::{fold, FIELD_KEY_LITERALS};
pub fn secret_key(key: &str) -> bool {
    let clean: String = fold(key).chars().filter(|c| c.is_alphanumeric()).collect();
    FIELD_KEY_LITERALS.iter().any(|word| clean.contains(*word))
}
/// Typed field dumps are record oriented. Never expose the unparsed remainder of a sensitive line.
/// The record-oriented form used by the current callers: refuses a sensitive line it cannot parse.
pub fn redact_labelled_fields_strict(text: &str) -> Result<String, &'static str> {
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
        redact_labelled_fields_strict("db field password: CONCEALED = \"sample\"\n").unwrap(),
        "db field password: ***\n"
    );
    assert!(redact_labelled_fields_strict("field token: \"partial").is_err());
}

use crate::agent::redact_credential_stores::LINE_NUMBER_GUTTER;
use crate::agent::redact_db_url::DSN_PW_PLACEHOLDER_RE;
use crate::native::pyre::{pattern, IM};

pub const YAML_CFG_NAMES: &str = r"(?:api[ _.\-]?key|token|secret|passwd|password|credential|client[ _.\-]?key[ _.\-]?data|(?:private|signing|encryption|master|hmac)[ _.\-]?key)";

pattern!(
    LABELLED_FIELD_RE,
    format!(
        concat!(
            r"(^[ \t]{{0,64}}{gutter}(?:db[ \t]{{1,8}})?field[ \t]{{1,8}}",
            r"[A-Za-z0-9_.\-]{{0,64}}{names}[A-Za-z0-9_.\-]{{0,64}})",
            r#"(:[ \t]{{0,16}}(?:[A-Za-z][A-Za-z0-9_\[\],.]{{0,63}}[ \t]{{0,16}}=[ \t]{{0,16}}|(?=['"])))"#,
            r#"("(?:\\[^\r\n]|[^"\\\r\n])*+"|'(?:''|[^'\r\n])*+'|['"][^\r\n]*+"#,
            r"|<[^<>\r\n]{{1,128}}>|\$\{{[^}}\r\n]{{1,128}}\}}|[^\s&]++)"
        ),
        gutter = LINE_NUMBER_GUTTER,
        names = YAML_CFG_NAMES
    ),
    IM
);

/// Mask the value of each labelled field dump whose key names a secret; keep the rest verbatim.
/// The key/value policy helpers are agent.redact's own, passed in by its caller.
pub fn redact_labelled_fields(
    text: &str,
    mask: &dyn Fn(&str) -> String,
    key_has_secret_keyword: &dyn Fn(&str) -> bool,
    has_password_keyword: &dyn Fn(&str) -> bool,
    should_redact_assignment: &dyn Fn(&str, &str, bool) -> bool,
) -> String {
    if !text.contains(':') || LABELLED_FIELD_RE.search(text).is_none() {
        return text.to_owned();
    }
    LABELLED_FIELD_RE
        .sub(text, |m| {
            let (key, sep, value) = (
                m.group(1).unwrap_or_default(),
                m.group(2).unwrap_or_default(),
                m.group(3).unwrap_or_default(),
            );
            let first = value.chars().next();
            let quote = match first {
                Some(q @ ('"' | '\'')) if value.chars().count() >= 2 && value.ends_with(q) => {
                    Some(q)
                }
                _ => None,
            };
            let inner = if quote.is_some() {
                &value[1..value.len() - 1]
            } else {
                value
            };
            // Empty, docs-placeholder and Helm/Jinja values are not credentials.
            if inner.is_empty()
                || DSN_PW_PLACEHOLDER_RE.is_full(inner)
                || (inner.starts_with("{{") && inner.ends_with("}}"))
            {
                return m.all().to_owned();
            }
            if !key_has_secret_keyword(key) {
                return m.all().to_owned();
            }
            // A typed dump's `= value` is judged as a token value, whatever its key's name exemptions.
            let policy_key = if sep.contains('=') && !has_password_keyword(key) {
                "api_token"
            } else {
                key
            };
            if !should_redact_assignment(policy_key, inner, true) {
                return m.all().to_owned();
            }
            let q = quote.map(String::from).unwrap_or_default();
            format!("{key}{sep}{q}{}{q}", mask(inner))
        })
        .into_owned()
}

#[cfg(test)]
mod upstream_field_tests {
    use super::*;

    #[test]
    fn labelled_dumps_mask_their_value() {
        let mask = |v: &str| format!("<{v}>");
        let yes = |_: &str| true;
        let gate = |_: &str, _: &str, _: bool| true;
        let run = |t: &str| redact_labelled_fields(t, &mask, &yes, &yes, &gate);
        assert_eq!(
            run("db field password: CONCEALED = \"sample\""),
            "db field password: CONCEALED = \"<sample>\""
        );
        assert_eq!(run("field api_key: 'k1'"), "field api_key: '<k1>'");
        assert_eq!(run("field token: <token>"), "field token: <token>");
        assert_eq!(run("field token: {{ x }}"), "field token: {{ x }}");
        assert_eq!(run("password: x"), "password: x");
        // Without a type or a quote the separator does not match.
        assert_eq!(run("field token: abc"), "field token: abc");
        assert_eq!(
            run("  3|field signing_key: STRING = abc&d"),
            "  3|field signing_key: STRING = <abc>&d"
        );
    }
}
