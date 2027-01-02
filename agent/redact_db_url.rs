use regex_lite::Regex;
use std::sync::LazyLock;
pub fn mask(text: &str) -> String {
    static USERINFO: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"([a-zA-Z][a-zA-Z0-9+.-]*://)[^/?#\s"']+@"#).expect("url credentials")
    });
    static PASSWORD: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?i)([?&;](?:sslpassword|password|passwd|pwd|access_token|api_key|token|signature|x-amz-signature)=)[^&#\s"'<>]+"#).expect("query credentials")
    });
    let safe = USERINFO.replace_all(text, "$1***@");
    PASSWORD.replace_all(&safe, "$1***").into_owned()
}

pub fn matches_userinfo_placeholder_words(value: &str) -> bool {
    matches!(
        value,
        "password" | "passwd" | "pass" | "pw" | "pwd" | "secret" | "token"
    )
}

use crate::native::pyre::{pattern, I};

// A docs placeholder is a lower-case or ALL-CAPS name in angle brackets or an upper-case env var reference.
pattern!(
    pub DSN_PW_PLACEHOLDER_RE,
    r"<(?:[a-z][a-z_ -]*|[A-Z][A-Z_ -]*)>|\$\{?[A-Z_][A-Z0-9_]*\}?|%[A-Z_][A-Z0-9_]*%"
);

/// A template (`{pw}`, `{{ pw }}`), docs placeholder or field name, never a literal secret.
pub fn is_userinfo_placeholder(password: &str) -> bool {
    (password.starts_with('{') && password.ends_with('}'))
        || DSN_PW_PLACEHOLDER_RE.is_full(password)
        || matches_userinfo_placeholder_words(&crate::native::pyre::casefold(password))
}

pattern!(
    DB_URL_QUERY_RE,
    r#"(?:postgres(?:ql)?|mysql|mariadb|mongodb|rediss?|amqps?)(?:\+[a-z0-9]++)?://(?:[^\s?#:]|:(?!//))*+\?[^\s#"<>]+"#,
    I
);
pattern!(QUERY_PW_KEY_RE, r"[?&;](?:(?:ssl)?password|passwd|pwd)=", I);
pattern!(QUERY_PW_HEAD_RE, r#"[^;&#\s"'<>]*+"#);
pattern!(QUERY_PW_REST_RE, r#"[^&#\s"'<>]*+"#);
pattern!(SIBLING_KEY_RE, r";[A-Za-z_][A-Za-z0-9_.-]*=");

fn is_template_value(value: &str) -> bool {
    value.starts_with('{') || value.starts_with("${") || is_userinfo_placeholder(value)
}

fn mask_query_params(query: &str) -> String {
    let mut out = String::new();
    let mut pos = 0;
    while let Some(key) = QUERY_PW_KEY_RE.search_from(query, pos) {
        let key_end = key.end();
        let head_end = QUERY_PW_HEAD_RE
            .match_at(query, key_end)
            .map_or(key_end, |m| m.end());
        let head = &query[key_end..head_end];
        out.push_str(&query[pos..key_end]);
        if is_template_value(head) && SIBLING_KEY_RE.match_at(query, head_end).is_some() {
            out.push_str(head);
            pos = head_end;
            continue;
        }
        pos = QUERY_PW_REST_RE
            .match_at(query, head_end)
            .map_or(head_end, |m| m.end());
        // A template is kept only as the whole value: ``PASSWORD;Zq7x`` or ``{pw};Zq7x`` is data.
        out.push_str(if pos == head_end && is_template_value(head) {
            head
        } else if pos > key_end {
            "***"
        } else {
            ""
        });
    }
    out.push_str(&query[pos..]);
    out
}

/// Mask `password=`/`pwd=`/`passwd=`/`sslpassword=` values in DB URL query strings.
pub fn redact_db_url_query_passwords(text: &str) -> String {
    DB_URL_QUERY_RE
        .sub(text, |u| mask_query_params(u.all()))
        .into_owned()
}

#[cfg(test)]
mod upstream_query_tests {
    use super::*;

    #[test]
    fn query_passwords_templates_and_siblings() {
        let cases = [
            (
                "postgresql://db/app?user=app&password=Zq7x&x=1",
                "postgresql://db/app?user=app&password=***&x=1",
            ),
            (
                "postgresql+psycopg2://db/app?PWD=Zq7x;a=b",
                "postgresql+psycopg2://db/app?PWD=***",
            ),
            (
                "mysql://db/?password=${PG};password=Zq7x",
                "mysql://db/?password=${PG};password=***",
            ),
            ("mysql://db/?password=${PG}", "mysql://db/?password=${PG}"),
            ("mysql://db/?password={pw};Zq7x", "mysql://db/?password=***"),
            (
                "redis://h/?sslpassword=<password>",
                "redis://h/?sslpassword=<password>",
            ),
            ("redis://h/?pwd=&a=1", "redis://h/?pwd=&a=1"),
            ("https://h/?password=Zq7x", "https://h/?password=Zq7x"),
        ];
        for (raw, want) in cases {
            assert_eq!(redact_db_url_query_passwords(raw), want, "{raw}");
        }
        for placeholder in [
            "{pw}",
            "<password>",
            "${REDIS_PASSWORD}",
            "%PG_PW%",
            "PassWord",
        ] {
            assert!(is_userinfo_placeholder(placeholder), "{placeholder}");
        }
        for secret in ["$ecretPassw0rd", "<Zq8x>", "hunter2"] {
            assert!(!is_userinfo_placeholder(secret), "{secret}");
        }
    }
}
