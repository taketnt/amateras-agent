use regex_lite::Regex;
use std::sync::LazyLock;
/// A quoted connection value may itself contain semicolons. Only resume at
/// the next known field after its closing quote.
pub fn mask(text: &str) -> String {
    static KEY: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?i)\b(?:pwd|password|passwd|sslpassword|accountkey|sharedaccesskey|clientsecret|accesskey|secretaccesskey)\s*=\s*"#).expect("connection credentials")
    });
    let mut out = String::new();
    let mut rest = text;
    while let Some(m) = KEY.find(rest) {
        out.push_str(&rest[..m.end()]);
        rest = &rest[m.end()..];
        let end = match rest.chars().next() {
            Some(c @ ('"' | '\'' | '{')) => {
                let end = if c == '{' { '}' } else { c };
                let mut iter = rest.char_indices().skip(1).peekable();
                let mut close = rest.len();
                while let Some((i, ch)) = iter.next() {
                    if ch == '\\' {
                        iter.next();
                        continue;
                    }
                    if ch == end {
                        if iter.peek().is_some_and(|(_, v)| *v == end) {
                            iter.next();
                            continue;
                        }
                        close = i + 1;
                        break;
                    }
                }
                close
            }
            _ => rest.find(';').unwrap_or(rest.len()),
        };
        out.push_str("***");
        rest = &rest[end..]
    }
    out.push_str(rest);
    out
}

use crate::native::pyre::{pattern, I};

// Azure connection-string keys: a key that opens a connection-string segment, with no space
// around `=` unless the value is a 16+ char base64 run carrying a digit. A SAS value is itself a
// query string: it runs through the `sig=` parameter and stops there or at a delimiter.
pattern!(
    pub CONNSTR_SECRET_KEY_RE,
    concat!(
        r#"(?P<flag>(?<![^;,?&'"\s])(?:AccountKey|SharedAccessKey|(?P<sas>SharedAccessSignature))"#,
        r#"(?:=|[ \t]*+=[ \t]*+(?=[A-Za-z+/]*[0-9])(?=[A-Za-z0-9+/]{16,}={0,2}(?![\w.(]))))"#,
        r#"(?P<value>(?(sas)(?:(?!sig=)[^;\s'"&),`|]++&)*+(?:sig=)?[^;\s'"&),`|]*+|[^;\s'"&]+))"#,
    ),
    I
);
pattern!(
    pub CONNSTR_GATE,
    r"(?:AccountKey|SharedAccessKey|SharedAccessSignature)",
    I
);

const KV_KEY_BOUNDARY: &str = r#"(?<![^\s;"'])"#;
pattern!(
    KV_CONNSTR_PW_RE,
    format!(r"{KV_KEY_BOUNDARY}(?:password|pwd)[ \t]*=[ \t]*"),
    I
);
pattern!(KV_CONNSTR_GATE_RE, r"(?:password|pwd)\s*=", I);
const KV_CONNSTR_KEYS: &str = r"host|server|data\s+source|address|addr|network\s+address|user\s*id|uid|user(?:name)?|database|dbname|hostaddr|initial\s+catalog|port";
pattern!(
    KV_CONNSTR_COMPANION_RE,
    format!(r"{KV_KEY_BOUNDARY}(?:{KV_CONNSTR_KEYS})[ \t]*="),
    I
);
pattern!(
    KV_SEMICOLON_FIELD_RE,
    format!(
        r";[ \t]*(?:{KV_CONNSTR_KEYS}|password|pwd|driver|encrypt|pooling|integrated\s+security|trusted_connection|trustservercertificate|sslmode|ssl\s+mode|timeout|connect(?:ion)?\s+timeout|application\s+name|search\s+path)[ \t]*="
    ),
    I
);
// A str.format, f-string or C# interpolation slot, not an ODBC-braced literal.
pattern!(
    FORMAT_SLOT_RE,
    r"\{\s*+(?:[A-Za-z0-9_](?:[^;{}@$&#!]|![rsa](?=\s*+[:}]))*+)?\}"
);

const WRAPPER_CLOSE_FOLLOWERS: &[u8] = b" \t\r\n,;)]}>/.+&|";

fn closes_wrapper(line: &[u8], j: usize) -> bool {
    j + 1 >= line.len() || WRAPPER_CLOSE_FOLLOWERS.contains(&line[j + 1])
}

/// End index of the value starting at `line[i]`; the scan never backtracks. Every delimiter is
/// ASCII, so a byte scan stops where Python's character scan stops.
fn kv_value_end(line: &str, i: usize, semicolon: bool) -> usize {
    let line = line.as_bytes();
    let n = line.len();
    if i >= n {
        return i;
    }
    let c = line[i];
    if semicolon {
        if c == b'{' {
            // ODBC braced value, `}}` escapes a brace
            let mut j = i + 1;
            while j < n {
                if line[j] == b'}' {
                    if j + 1 < n && line[j + 1] == b'}' {
                        j += 2;
                        continue;
                    }
                    return j + 1;
                }
                j += 1;
            }
            return n;
        }
        if c == b'"' || c == b'\'' {
            // ADO.NET quoting, doubled quote escapes
            let mut j = i + 1;
            while j < n {
                if line[j] == c {
                    if j + 1 < n && line[j + 1] == c {
                        j += 2;
                        continue;
                    }
                    return j + 1;
                }
                j += 1;
            }
            return n;
        }
        let mut j = i;
        while j < n
            && !b";\r\n".contains(&line[j])
            && !(matches!(line[j], b'"' | b'\'') && closes_wrapper(line, j))
        {
            j += 1;
        }
        while j > i && matches!(line[j - 1], b' ' | b'\t') {
            j -= 1; // trailing padding stays visible
        }
        return j;
    }
    // libpq conninfo: quoted or unquoted, backslash escapes any character.
    if c == b'"' || c == b'\'' {
        let mut j = i + 1;
        while j < n {
            if line[j] == b'\\' {
                j += 2;
                continue;
            }
            if line[j] == c {
                return j + 1;
            }
            j += 1;
        }
        return n;
    }
    let mut j = i;
    while j < n {
        if line[j] == b'\\' {
            j += 2;
            continue;
        }
        // A closing quote is the shell quoting that wraps the conninfo.
        if b" \t\r\n".contains(&line[j])
            || (matches!(line[j], b'"' | b'\'') && closes_wrapper(line, j))
        {
            break;
        }
        j += 1;
    }
    j.min(n)
}

/// A backslash escape can step into a multi-byte character; the byte scan then runs on to the
/// next ASCII delimiter, so the end is a boundary except at the end of the line.
fn boundary(line: &str, mut end: usize) -> usize {
    while !line.is_char_boundary(end) {
        end += 1;
    }
    end
}

fn redact_kv_connection_line(line: &str, code_file: bool) -> String {
    if KV_CONNSTR_GATE_RE.search(line).is_none() || KV_CONNSTR_COMPANION_RE.search(line).is_none() {
        return line.to_owned();
    }
    let semicolon = KV_SEMICOLON_FIELD_RE.search(line).is_some();
    let bytes = line.as_bytes();
    let mut out = String::new();
    let (mut pos, mut scanned) = (0, 0);
    let mut changed = false;
    for m in KV_CONNSTR_PW_RE.finditer(line) {
        if m.start() < scanned {
            continue; // inside a value already scanned
        }
        let vstart = m.end();
        let vend = boundary(line, kv_value_end(line, vstart, semicolon));
        let value = &line[vstart..vend];
        // `the pwd= flag`: space after `=` but not before it is prose, not an empty value.
        let eq = m.start() + line[m.start()..m.end()].rfind('=').unwrap_or(0);
        if value.is_empty()
            || (!semicolon
                && matches!(bytes[m.end() - 1], b' ' | b'\t')
                && !matches!(bytes[eq - 1], b' ' | b'\t'))
        {
            continue;
        }
        scanned = vend;
        let bare = value.trim_matches(['"', '\'']);
        if code_file
            && (bare.starts_with('{') || bare.starts_with("${"))
            && bare.ends_with('}')
            && (!semicolon || bare.starts_with("${") || FORMAT_SLOT_RE.is_full(bare))
            && !kv_key_inside(line, vstart, vend)
        {
            continue;
        }
        let first = value.as_bytes()[0];
        let masked = if first == b'{' && semicolon {
            "{***}".to_owned()
        } else if matches!(first, b'"' | b'\'')
            && value.chars().count() > 1
            && value.as_bytes()[value.len() - 1] == first
        {
            format!("{0}***{0}", first as char)
        } else {
            "***".to_owned()
        };
        out.push_str(&line[pos..vstart]);
        out.push_str(&masked);
        pos = vend;
        changed = true;
    }
    if !changed {
        return line.to_owned();
    }
    out.push_str(&line[pos..]);
    out
}

/// `_KV_CONNSTR_PW_RE.search(line, vstart, vend)`: a key inside the value, with the lookbehind
/// reading the line before `vstart` and the match ending by `vend`.
fn kv_key_inside(line: &str, vstart: usize, vend: usize) -> bool {
    KV_CONNSTR_PW_RE
        .search_from(&line[..vend], vstart)
        .is_some()
}

/// Mask `Password=`/`Pwd=` values inside keyword/value connection strings, one companion-key
/// scan per line.
pub fn redact_kv_connection_strings(text: &str, code_file: bool) -> String {
    crate::native::pyre::splitlines(text, true)
        .into_iter()
        .map(|line| redact_kv_connection_line(line, code_file))
        .collect()
}

#[cfg(test)]
mod upstream_connstr_tests {
    use super::*;

    #[test]
    fn keyword_value_connection_strings() {
        let cases = [
            (
                "Host=db;Username=app;Password=s3cret;Database=x",
                false,
                "Host=db;Username=app;Password=***;Database=x",
            ),
            (
                "psql \"host=db user=app password=s3cret dbname=x\"",
                false,
                "psql \"host=db user=app password=*** dbname=x\"",
            ),
            (
                "Server=db;PWD={Zq7x;LmP2};Uid=a",
                false,
                "Server=db;PWD={***};Uid=a",
            ),
            (
                "Server=db;Password='it''s';Uid=a",
                false,
                "Server=db;Password='***';Uid=a",
            ),
            (
                "Server=db;Password={0};Uid=a",
                true,
                "Server=db;Password={0};Uid=a",
            ),
            (
                "Server=db;Password={0};Uid=a",
                false,
                "Server=db;Password={***};Uid=a",
            ),
            (
                "host=db password=${DB_PASS}",
                true,
                "host=db password=${DB_PASS}",
            ),
            (
                "the pwd= flag and host=db",
                false,
                "the pwd= flag and host=db",
            ),
            ("the password= field", false, "the password= field"),
            (
                "Server=db;Password=x   ;Uid=a\r\nnext",
                false,
                "Server=db;Password=***   ;Uid=a\r\nnext",
            ),
        ];
        for (raw, code, want) in cases {
            assert_eq!(redact_kv_connection_strings(raw, code), want, "{raw}");
        }
    }

    #[test]
    fn azure_keys_open_a_segment() {
        let sas = "SharedAccessSignature=sv=2020&ss=b&sig=abc%2Bdef&se=1";
        let m = CONNSTR_SECRET_KEY_RE.search(sas).expect("sas");
        assert_eq!(m.named("value"), Some("sv=2020&ss=b&sig=abc%2Bdef"));
        let key = CONNSTR_SECRET_KEY_RE
            .search("DefaultEndpointsProtocol=https;AccountKey=Zm9vYmFy==;x")
            .expect("key");
        assert_eq!(key.named("value"), Some("Zm9vYmFy=="));
        assert!(CONNSTR_SECRET_KEY_RE
            .search("this.accountKey = x")
            .is_none());
        assert!(CONNSTR_SECRET_KEY_RE
            .search("AccountKey = Zm9vYmFyYmF6cXV4MTIz")
            .is_some());
        assert!(CONNSTR_GATE.search("sharedaccesskey").is_some());
    }
}
