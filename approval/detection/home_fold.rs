//! Normalize application and user home spellings for static inspection only.
use std::{env, path::Path};
fn user_home() -> Option<String> {
    ["HOME", "USERPROFILE"]
        .iter()
        .find_map(|k| env::var(k).ok().filter(|s| !s.is_empty()))
}
fn forms(path: &str) -> Vec<String> {
    let p = path.replace('\\', "/");
    let p = p.trim_end_matches('/');
    if p.is_empty() || p.ends_with(':') {
        return vec![];
    }
    let mut out = vec![p.to_string()];
    if p.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
        && p.as_bytes().get(1..3) == Some(b":/")
    {
        let letter = &p[..1];
        for drive in [letter.to_lowercase(), letter.to_uppercase()] {
            out.push(format!("/{drive}/{}", &p[3..]));
        }
    }
    out
}
fn paths(path: &str) -> Vec<String> {
    let mut out = forms(path);
    if let Ok(real) = Path::new(path).canonicalize() {
        out.extend(forms(&real.to_string_lossy()));
    }
    out
}
fn below<'a>(p: &'a str, root: &str) -> Option<&'a str> {
    let head = p.get(..root.len())?;
    if head == root || (cfg!(windows) && head.eq_ignore_ascii_case(root)) {
        p[root.len()..].strip_prefix('/')
    } else {
        None
    }
}
fn fold(s: &str, mut roots: Vec<String>, replacement: &str, bare: bool) -> String {
    roots.retain(|s| !s.is_empty());
    roots.sort_by_key(|s| std::cmp::Reverse(s.len()));
    roots.dedup();
    let mut result = String::new();
    let mut rest = s;
    while !rest.is_empty() {
        let mut matched = false;
        if result
            .chars()
            .next_back()
            .is_none_or(|c| c.is_whitespace() || "'\"\x60=;|&<>(:".contains(c))
        {
            for root in &roots {
                let mut part = rest;
                let mut ok = true;
                for c in root.chars() {
                    if c == '/' {
                        if !part.starts_with(['/', '\\']) {
                            ok = false;
                            break;
                        }
                        part = part.trim_start_matches(['/', '\\']);
                    } else {
                        if c == ' ' && part.starts_with("\\ ") {
                            part = &part[1..];
                        }
                        let Some(next) = part.chars().next() else {
                            ok = false;
                            break;
                        };
                        if next != c && !(cfg!(windows) && next.eq_ignore_ascii_case(&c)) {
                            ok = false;
                            break;
                        }
                        part = &part[next.len_utf8()..];
                    }
                }
                if !ok {
                    continue;
                }
                let has_tail = part.starts_with(['/', '\\']);
                if !has_tail
                    && (!bare
                        || part
                            .chars()
                            .next()
                            .is_some_and(|c| !c.is_whitespace() && !"'\"\x60*;|&<>()".contains(c)))
                {
                    continue;
                }
                result.push_str(replacement);
                if has_tail {
                    while let Some(c) = part.chars().next() {
                        if c.is_whitespace() || "'\"\x60;|&<>()".contains(c) {
                            break;
                        }
                        if c == '\\' && part[1..].starts_with([' ', '\t']) {
                            break;
                        }
                        if c == '\\' || c == '/' {
                            result.push('/');
                            part = part.trim_start_matches(['/', '\\']);
                        } else {
                            result.push(c);
                            part = &part[c.len_utf8()..];
                        }
                    }
                }
                rest = part;
                matched = true;
                break;
            }
        }
        if !matched {
            let c = rest.chars().next().unwrap();
            result.push(c);
            rest = &rest[c.len_utf8()..];
        }
    }
    result
}
pub fn rewrite_resolved_user_home(command: &str) -> String {
    user_home().map_or_else(|| command.into(), |p| fold(command, paths(&p), "~", false))
}
pub fn rewrite_resolved_amateras_home(command: &str) -> String {
    let home = user_home();
    let mut roots: Vec<String> = vec![
        "~/.amateras".into(),
        "$AMATERAS_HOME".into(),
        "\x24{AMATERAS_HOME}".into(),
        "%AMATERAS_HOME%".into(),
    ];
    if let Some(h) = &home {
        roots.extend(paths(&format!("{h}/.amateras")));
    }
    if let Ok(h) = env::var("AMATERAS_HOME") {
        if !h.is_empty() {
            roots.extend(paths(&h));
        }
    }
    let absolute = roots.clone();
    for key in ["HOME", "USERPROFILE", "LOCALAPPDATA", "APPDATA"] {
        let dir = if key == "HOME" {
            home.clone()
        } else {
            env::var(key).ok()
        };
        let mut prefixes = vec![
            format!("${key}"),
            format!("\x24{{{key}}}"),
            format!("%{key}%"),
        ];
        if key == "HOME" {
            prefixes.push("~".into());
        }
        for prefix in prefixes {
            if key == "HOME" {
                roots.push(format!("{prefix}/.amateras"))
            }
            if let Some(dir) = &dir {
                for root in forms(dir) {
                    for candidate in &absolute {
                        if let Some(tail) = below(candidate, &root) {
                            roots.push(format!("{prefix}/{tail}"))
                        }
                    }
                }
            }
        }
    }
    fold(command, roots, "~/.amateras", true)
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[
        Input::new("APPDATA", InputType::Text, None),
        Input::new("HOME", InputType::Text, None),
        Input::new("LOCALAPPDATA", InputType::Text, None),
        Input::new("USERPROFILE", InputType::Text, None),
    ]
};
