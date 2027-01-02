use regex_lite::Regex;
use std::sync::LazyLock;
pub fn mask(line: &str) -> String {
    static STORE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?i)(?:^|[ \t])(?:machine\s+\S+\s+login|default\s+login|credential_process\s*=|aws_(?:secret_access_key|session_token)\s*=|(?:password|passwd)\s+\S+)|(?:^|/):?_authToken\s*=|^\s*[^:\s]+:[0-9*]+:[^:\s]+:[^:\s]+:"#).expect("credential store")
    });
    if STORE.is_match(line) {
        "***".into()
    } else {
        line.into()
    }
}

pub fn matches_netrc_keywords(value: &str) -> bool {
    matches!(value, "machine" | "login" | "password" | "account" | "port")
}

use crate::native::pyre::{pattern, Match, IM, M};

pub const SECRET_CFG_NAMES: &str =
    r"(?:api[ _.\-]?key|token|secret|passwd|password|credential|auth)";
/// Rendered line-number prefix: `5|line` (read_file), `6:line` (grep -n), `7-line` (grep context
/// lines) and `     8\tline` (cat -n / nl). Callers put the only leading `[ \t]*` in front of it.
pub const LINE_NUMBER_GUTTER: &str = r"(?:[0-9]+(?:[|:\-]|\t)[ \t]*)?";

/// Necessary substrings for the equals-only assignment passes: every cookie, ENV and config key
/// holds one. `fold` covers the non-ASCII letters IGNORECASE accepts.
pub fn may_have_assignment_key(text: &str) -> bool {
    let low = super::redaction::gates::fold(text);
    [
        "cookie",
        "key",
        "token",
        "secret",
        "pass",
        "pw",
        "credential",
        "auth",
    ]
    .iter()
    .any(|word| low.contains(word))
}

// AWS `credential_process` holds the helper command that fetches the credential, not the secret.
// Only the key of such a line below an INI `[section]` header is exempt.
pattern!(
    pub INI_SECTION_RE,
    format!(r"^[ \t]*{LINE_NUMBER_GUTTER}\[[^\[\]\s][^\[\]\r\n]*\][ \t]*+$"),
    M
);
pattern!(
    AWS_CREDENTIAL_PROCESS_KEY_RE,
    format!(r"^[ \t]*{LINE_NUMBER_GUTTER}credential_process[ \t]*+=[ \t]*+"),
    M
);

/// Spans of the `credential_process =` keys that follow an INI section header.
pub fn aws_credential_process_keys(text: &str) -> Vec<(usize, usize)> {
    if !text.contains("credential_process") {
        return Vec::new();
    }
    let Some(header) = INI_SECTION_RE.search(text) else {
        return Vec::new();
    };
    let mut spans = Vec::new();
    let mut pos = header.end();
    while let Some(m) = (pos <= text.len())
        .then(|| AWS_CREDENTIAL_PROCESS_KEY_RE.search_from(text, pos))
        .flatten()
    {
        spans.push((m.start(), m.end()));
        pos = if m.end() > m.start() {
            m.end()
        } else {
            m.end() + 1
        };
    }
    spans
}

/// Apply `fn` to the text between `spans`; the spans themselves are kept verbatim. A segment that
/// follows a span is mid-line, so it is passed behind a NUL that `^`-anchored passes cannot take
/// for a line start.
pub fn outside_spans(text: &str, spans: &[(usize, usize)], f: impl Fn(&str) -> String) -> String {
    let behind_nul = |segment: &str| {
        let out = f(&format!("\0{segment}"));
        out.strip_prefix('\0').map(str::to_owned).unwrap_or(out)
    };
    let mut out = String::new();
    let mut pos = 0;
    for &(start, end) in spans {
        let segment = &text[pos..start];
        out.push_str(&if pos > 0 {
            behind_nul(segment)
        } else {
            f(segment)
        });
        out.push_str(&text[start..end]);
        pos = end;
    }
    out.push_str(&if pos > 0 {
        behind_nul(&text[pos..])
    } else {
        f(text)
    });
    out
}

// Credential-store lines that have no `KEY=value` shape: `.netrc`, `.pgpass` and `.npmrc`.
pattern!(
    NETRC_LINE_RE,
    format!(
        r"^([ \t]*{LINE_NUMBER_GUTTER})((?:machine|default|login|account|port|password)\b[^\r\n]*)"
    ),
    M
);
const NETRC_KEYWORDS: [&str; 5] = ["machine", "login", "password", "account", "port"];
// A token may hold a backslash escape, as netrc parsers read it.
pattern!(NETRC_TOKEN_RE, r#""(?:\\.|[^"\\\r\n])*+"?|(?:\\.|\S)++"#);
pattern!(
    PGPASS_RE,
    format!(r"(^[ \t]*{LINE_NUMBER_GUTTER}(?:[^:\s=#]*:){{2}}(?:[^:\s]*:){{2}})(\S[^\r\n]*)"),
    M
);
// npm expands `${NAME}` / `${NAME?}` here: a value that is only that reference names a variable.
pattern!(
    NPMRC_RE,
    r#"(:_(?:authToken|auth|password)[ \t]*=[ \t]*)(?!"?\$\{\w+\??\}"?[ \t\r]*$)(\S(?:[^\r\n]*\S)?)"#,
    M
);
fn credential_store_res() -> [&'static crate::native::pyre::Pattern; 2] {
    [&PGPASS_RE, &NPMRC_RE]
}

fn ini_assign(delimiter: &str) -> String {
    format!(
        r"(^[ \t]*{LINE_NUMBER_GUTTER}([A-Za-z0-9_.\-]*+(?:(?<=api) (?=key)[A-Za-z0-9_.\-]*+)?+)(?:[ \t]++{d}[ \t]*+|{d}[ \t]++|{d}(?=\S+[ \t]+[^\s#])))(\S(?:[^\r\n]*\S)?)",
        d = delimiter
    )
}
pattern!(INI_SPACED_ASSIGN_RE, ini_assign("="), IM);
// `:` only below an INI `[section]` header: in YAML `key: "<placeholder>"` is the assignment pass's business.
pattern!(INI_COLON_ASSIGN_RE, ini_assign("[=:]"), IM);
pattern!(pub CFG_SECRET_WORD_RE, SECRET_CFG_NAMES, crate::native::pyre::I);

fn already_masked(value: &str) -> bool {
    value == "***" || value.starts_with("«redacted")
}

/// Mask the value of every credential-store line: in a credential store the value is a secret
/// whatever it looks like. `should_redact(key, value)` is the assignment gate, applied to the INI
/// pass. AWS `credential_process` command lines are left to the caller.
pub fn redact_credential_store_lines(
    text: &str,
    mask: &dyn Fn(&str) -> String,
    should_redact: &dyn Fn(&str, &str) -> bool,
) -> String {
    let sub = |m: &Match<'_>| {
        let value = m.group(2).unwrap_or_default();
        if already_masked(value) {
            return m.all().to_owned();
        }
        format!("{}{}", m.group(1).unwrap_or_default(), mask(value))
    };
    let netrc_sub = |m: &Match<'_>| {
        let line = m.group(2).unwrap_or_default();
        let mut out = String::new();
        let mut pos = 0;
        let (mut keyword, mut prev): (Option<&str>, Option<&str>) = (None, None);
        for tok in NETRC_TOKEN_RE.finditer(line) {
            let value = tok.all();
            // The token after a keyword is its value; a non-keyword after any `password` token is
            // masked too: `login password X` is ambiguous, so fail closed.
            let secret = keyword == Some("password")
                || (prev == Some("password") && !NETRC_KEYWORDS.contains(&value));
            // A bare `=`/`:` is an INI `password = x` line, left to the INI pass.
            let bare = value.trim_start_matches(['=', ':']);
            if secret && !bare.is_empty() && !already_masked(bare) {
                out.push_str(&line[pos..tok.start()]);
                out.push_str(&mask(value));
                pos = tok.end();
            }
            keyword = if keyword.is_some() {
                None
            } else {
                NETRC_KEYWORDS.contains(&value).then_some(value)
            };
            prev = Some(value);
        }
        format!("{}{}{}", m.group(1).unwrap_or_default(), out, &line[pos..])
    };
    let ini_sub = |m: &Match<'_>| {
        let (key, value) = (
            m.group(1).unwrap_or_default(),
            m.group(3).unwrap_or_default(),
        );
        if CFG_SECRET_WORD_RE
            .search(m.group(2).unwrap_or_default())
            .is_none()
            || !should_redact(key, value)
        {
            return m.all().to_owned();
        }
        format!("{key}{}", mask(value))
    };
    // INI first: the netrc scan would mask only the first word of `password =a b`.
    let ini_re = if INI_SECTION_RE.search(text).is_some() {
        &*INI_COLON_ASSIGN_RE
    } else {
        &*INI_SPACED_ASSIGN_RE
    };
    let text = outside_spans(text, &aws_credential_process_keys(text), |t| {
        ini_re.sub(t, ini_sub).into_owned()
    });
    let mut text = NETRC_LINE_RE.sub(&text, netrc_sub).into_owned();
    for pattern in credential_store_res() {
        text = pattern.sub(&text, sub).into_owned();
    }
    text
}

#[cfg(test)]
mod upstream_store_tests {
    use super::*;

    #[test]
    fn credential_store_values_are_masked() {
        let mask = |v: &str| format!("<{v}>");
        let yes = |_: &str, _: &str| true;
        let run = |t: &str| redact_credential_store_lines(t, &mask, &yes);
        assert_eq!(
            run("machine h login u password Zq7x"),
            "machine h login u password <Zq7x>"
        );
        assert_eq!(
            run("login password password X"),
            "login password password <X>"
        );
        assert_eq!(
            run("db:5432:app:user:s3 cret"),
            "db:5432:app:user:<s3 cret>"
        );
        assert_eq!(run("PATH=/a:/b:/c:/d:/e"), "PATH=/a:/b:/c:/d:/e");
        assert_eq!(
            run("//registry/:_authToken=npm_abc"),
            "//registry/:_authToken=<npm_abc>"
        );
        assert_eq!(
            run("//r/:_authToken=${NPM_TOKEN}"),
            "//r/:_authToken=${NPM_TOKEN}"
        );
        assert_eq!(run("password = a b"), "password = <a b>");
        assert_eq!(run("api key = k1"), "api key = <k1>");
        assert_eq!(
            run("[default]\npassword: hunter2"),
            "[default]\npassword: <hunter2>"
        );
        assert_eq!(run("password: hunter2"), "password: hunter2");
        let aws = "[profile x]\ncredential_process = helper --token abc";
        assert_eq!(aws_credential_process_keys(aws).len(), 1);
        assert_eq!(run(aws), aws);
        assert!(may_have_assignment_key("MY_PASSWD") && !may_have_assignment_key("hello"));
        assert_eq!(
            outside_spans("ab[k]cd", &[(2, 5)], |s| s.to_uppercase()),
            "AB[k]CD"
        );
    }
}
