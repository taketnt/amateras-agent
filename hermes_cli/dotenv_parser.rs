//! Parse local profile settings without consulting or changing the process environment.
use super::config_env_refs::{Environment, Snapshot};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::Path,
};

pub type Assignment = (String, Option<String>);

fn latin(data: &[u8]) -> String {
    data.iter().copied().map(char::from).collect()
}

pub fn decode_dotenv_bytes(raw: &[u8], utf16: bool, strip_nul: bool) -> String {
    let mut s = if utf16 && (raw.starts_with(&[255, 254]) || raw.starts_with(&[254, 255])) {
        let pairs: Vec<_> = raw[2..]
            .chunks_exact(2)
            .map(|p| {
                if raw[0] == 255 {
                    u16::from_le_bytes([p[0], p[1]])
                } else {
                    u16::from_be_bytes([p[0], p[1]])
                }
            })
            .collect();
        if raw.len() % 2 == 0 {
            String::from_utf16(&pairs)
                .map(|s| s.replace("\r\n", "\n").replace('\r', "\n"))
                .unwrap_or_else(|_| latin(raw))
        } else {
            latin(raw)
        }
    } else {
        let bytes = raw.strip_prefix(b"\xef\xbb\xbf").unwrap_or(raw);
        std::str::from_utf8(bytes)
            .map(str::to_owned)
            .unwrap_or_else(|_| latin(bytes))
    };
    if strip_nul {
        s.retain(|c| c != '\0');
    }
    s
}

pub struct Binding<'a> {
    pub original: &'a str,
    pub assignment: Option<Assignment>,
    pub error: bool,
    pub quoted_name: bool,
}

fn quoted(s: &str, quote: char) -> Option<(String, &str)> {
    let mut chars = s[1..].char_indices();
    let mut value = String::new();
    while let Some((i, c)) = chars.next() {
        if c == quote {
            return Some((value, &s[i + 2..]));
        }
        if c != '\\' {
            value.push(c);
            continue;
        }
        let (_, next) = chars.next()?;
        let decoded = match next {
            '\\' | '\'' => next,
            '"' if quote == '"' => '"',
            'n' if quote == '"' => '\n',
            't' if quote == '"' => '\t',
            'r' if quote == '"' => '\r',
            'b' if quote == '"' => '\x08',
            'f' if quote == '"' => '\x0c',
            'a' if quote == '"' => '\x07',
            'v' if quote == '"' => '\x0b',
            _ => {
                value.push('\\');
                next
            }
        };
        value.push(decoded);
    }
    None
}

fn line(s: &str) -> (&str, &str) {
    let at = s.find(['\r', '\n']).unwrap_or(s.len());
    let end = &s[at..];
    let rest = end
        .strip_prefix("\r\n")
        .or_else(|| end.strip_prefix(['\r', '\n']))
        .unwrap_or(end);
    (&s[..at], rest)
}

fn horizontal(s: &str) -> &str {
    s.trim_start_matches(|c: char| c.is_whitespace() && !matches!(c, '\n' | '\r'))
}

fn binding(s: &str) -> Option<(Assignment, &str, bool)> {
    let quoted_name = s.starts_with('\'');
    let (name, rest) = if let Some(key) = s.strip_prefix('\'') {
        let (name, rest) = key.split_once('\'')?;
        (name, rest)
    } else {
        let n = s
            .find(|c: char| c.is_whitespace() || matches!(c, '=' | '#'))
            .unwrap_or(s.len());
        s.split_at(n)
    };
    if name.is_empty() {
        return None;
    }
    let (value, tail) = if let Some(v) = horizontal(rest).strip_prefix('=') {
        let v = horizontal(v);
        match v.chars().next() {
            Some(q @ ('\'' | '"')) => {
                let (value, tail) = quoted(v, q)?;
                (Some(value), tail)
            }
            _ => {
                let (raw, rest) = line(v);
                let end = raw
                    .match_indices('#')
                    .find(|(i, _)| raw[..*i].ends_with(char::is_whitespace))
                    .map_or(raw.len(), |(i, _)| i);
                return Some((
                    (name.into(), Some(raw[..end].trim_end().into())),
                    rest,
                    quoted_name,
                ));
            }
        }
    } else {
        (None, rest)
    };
    let (comment, rest) = line(horizontal(tail));
    if !comment.is_empty() && !comment.starts_with('#') {
        return None;
    }
    Some(((name.into(), value), rest, quoted_name))
}

pub fn parse_dotenv_bindings_text(mut text: &str) -> Vec<Binding<'_>> {
    let mut result = Vec::new();
    while !text.is_empty() {
        let start = text;
        let raw = horizontal(text);
        let content = raw
            .strip_prefix("export")
            .filter(|s| s.starts_with([' ', '\t']))
            .map(horizontal)
            .unwrap_or(raw);
        let (assignment, error, quoted_name) =
            if line(content).0.is_empty() || content.starts_with('#') {
                text = line(text).1;
                (None, false, false)
            } else if let Some((pair, rest, quoted_name)) = binding(content) {
                text = rest;
                (Some(pair), false, quoted_name)
            } else {
                text = line(text).1;
                (None, true, false)
            };
        result.push(Binding {
            original: &start[..start.len() - text.len()],
            assignment,
            error,
            quoted_name,
        });
    }
    result
}

pub fn parse_dotenv_text(text: &str) -> Vec<Assignment> {
    parse_dotenv_bindings_text(text)
        .into_iter()
        .filter_map(|b| b.assignment)
        .collect()
}

pub fn parse_dotenv_file(path: &Path, utf16: bool, strip_nul: bool) -> io::Result<Vec<Assignment>> {
    Ok(parse_dotenv_text(&decode_dotenv_bytes(
        &fs::read(path)?,
        utf16,
        strip_nul,
    )))
}

fn raw_text(raw: &[u8]) -> String {
    latin(raw.strip_prefix(b"\xef\xbb\xbf").unwrap_or(raw))
}

pub fn dotenv_assigned(raw: &[u8]) -> Vec<String> {
    parse_dotenv_text(&raw_text(raw))
        .into_iter()
        .map(|(name, _)| name)
        .collect()
}

pub fn dotenv_has_quoted_name(raw: &[u8], key: &str) -> bool {
    parse_dotenv_bindings_text(&raw_text(raw))
        .iter()
        .any(|b| b.quoted_name && b.assignment.as_ref().is_some_and(|(k, _)| k == key))
}

pub fn dotenv_multiline(raw: &[u8]) -> bool {
    parse_dotenv_bindings_text(&raw_text(raw))
        .iter()
        .any(|b| b.assignment.is_some() && b.original.trim().contains('\n'))
}

fn expand(mut text: &str, mut resolve: impl FnMut(&str, &str) -> String) -> String {
    let mut out = String::new();
    while let Some((before, after)) = text.split_once("${") {
        out.push_str(before);
        let Some((expr, rest)) = after.split_once('}') else {
            out.push_str("${");
            out.push_str(after);
            return out;
        };
        let (key, fallback) = expr.split_once(":-").unwrap_or((expr, ""));
        if key.contains(':') {
            out.push_str("${");
            text = after;
        } else {
            out.push_str(&resolve(key, fallback));
            text = rest;
        }
    }
    out.push_str(text);
    out
}

pub fn resolve_dotenv_assignments(
    assignments: &[Assignment],
    lookup: &Environment,
    override_env: bool,
    mut live: Option<&mut Environment>,
    live_name: impl Fn(&str) -> bool,
) -> Snapshot {
    let mut result = Snapshot::new();
    for (name, value) in assignments {
        let Some(raw) = value else {
            result.entry(name.clone()).or_default();
            continue;
        };
        let live_value = live.as_deref_mut().map(|map| {
            let v = expand(raw, |key, fallback| {
                map.get(key).cloned().unwrap_or_else(|| fallback.into())
            });
            map.insert(name.clone(), v.clone());
            v
        });
        let value = live_value.filter(|_| live_name(name)).unwrap_or_else(|| {
            expand(raw, |key, fallback| {
                let prior = result.get(key).and_then(Option::as_ref);
                let outer = lookup.get(key);
                let selected = if override_env {
                    prior.or(outer)
                } else {
                    outer.or(prior)
                };
                selected.cloned().unwrap_or_else(|| fallback.into())
            })
        });
        result.insert(name.clone(), Some(value));
    }
    result
}

pub fn load_dotenv_dict(path: &Path, lookup: &Environment, override_env: bool) -> Environment {
    let entries = parse_dotenv_file(path, true, true).unwrap_or_default();
    resolve_dotenv_assignments(&entries, lookup, override_env, None, |_| false)
        .into_iter()
        .filter_map(|(k, v)| v.map(|s| (k, s)))
        .collect()
}

pub fn outside_env_reads(entries: &[Assignment]) -> BTreeMap<String, BTreeSet<String>> {
    let mut external = BTreeMap::<String, BTreeSet<String>>::new();
    for (name, raw) in entries {
        let Some(value) = raw else { continue };
        let mut reads = BTreeSet::new();
        expand(value, |key, _| {
            if let Some(keys) = external.get(key) {
                reads.extend(keys.iter().cloned());
            } else {
                reads.insert(key.to_owned());
            }
            String::new()
        });
        external.insert(name.clone(), reads);
    }
    external
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodings_and_multiline_assignments() {
        assert_eq!(
            decode_dotenv_bytes(&[254, 255, 0, 65, 0, 0], true, true),
            "A"
        );
        assert_eq!(decode_dotenv_bytes(b"\xef\xbb\xbf\xe9", true, true), "é");
        let raw = b"export 'X'=\"a\nb\" # ok\nY=a#b # omit\nerror here\nZ\n";
        assert!(dotenv_multiline(raw));
        assert!(dotenv_has_quoted_name(raw, "X"));
        assert_eq!(dotenv_assigned(raw), ["X", "Y", "Z"]);
        let parsed = parse_dotenv_text(&raw_text(raw));
        assert_eq!(parsed[0].1.as_deref(), Some("a\nb"));
        assert_eq!(parsed[1].1.as_deref(), Some("a#b"));
        assert_eq!(parsed[2].1, None);
    }

    #[test]
    fn bare_keys_and_live_values_do_not_leak_across_profiles() {
        let list = parse_dotenv_text("A\nB=${A}\nC=${B}\nD=${UNKNOWN:-safe}\nB\n");
        let env = Environment::from([("A".into(), "profile".into())]);
        let mut live = Environment::from([("A".into(), "launch".into())]);
        let got = resolve_dotenv_assignments(&list, &env, true, Some(&mut live), |k| k == "C");
        assert_eq!(got["A"], None);
        assert_eq!(got["B"].as_deref(), Some("profile"));
        assert_eq!(got["C"].as_deref(), Some("launch"));
        assert_eq!(got["D"].as_deref(), Some("safe"));
        assert_eq!(outside_env_reads(&list)["C"], BTreeSet::from(["A".into()]));
    }
}
