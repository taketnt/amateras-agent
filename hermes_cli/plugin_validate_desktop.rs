//! Local desktop review. These lexical checks supplement an independent parser.
pub type Hit = (&'static str, usize);

pub fn is_desktop_surface(path: &str, root_entry: bool) -> bool {
    if !path.ends_with(".js") || path.split('/').any(|p| matches!(p, "" | "." | "..")) {
        return false;
    }
    if path.contains('/') {
        path.starts_with("desktop/")
    } else {
        path == "plugin.js" || root_entry
    }
}

fn strip_comments(source: &str) -> String {
    let mut chars = source.chars().peekable();
    let mut out = String::with_capacity(source.len());
    let mut quote = None;
    while let Some(ch) = chars.next() {
        if let Some(q) = quote {
            out.push(ch);
            if ch == '\\' {
                if let Some(next) = chars.next() {
                    out.push(next);
                }
            } else if q == ch {
                quote = None;
            }
            continue;
        }
        if matches!(ch, '"' | '\'' | '\u{60}') {
            quote = Some(ch);
        }
        if ch == '/' && chars.peek() == Some(&'/') {
            for c in chars.by_ref() {
                if c == '\n' {
                    out.push(c);
                    break;
                }
            }
        } else if ch == '/' && chars.peek() == Some(&'*') {
            chars.next();
            out.push(' ');
            while let Some(c) = chars.next() {
                if c == '\n' {
                    out.push(c);
                }
                if c == '*' && chars.peek() == Some(&'/') {
                    chars.next();
                    break;
                }
            }
        } else {
            out.push(ch);
        }
    }
    out
}

fn selectors(line: &str) -> bool {
    [
        "slot",
        "tour",
        "sidebar",
        "testid",
        "tree-",
        "pane-host",
        "titlebar-cluster",
    ]
    .iter()
    .any(|tag| line.contains(&format!("[data-{tag}")))
}

fn collect(source: &str, review: bool) -> Vec<Hit> {
    let stripped = strip_comments(source);
    let mut hits = Vec::new();
    for (index, line) in stripped.lines().enumerate() {
        let n = index + 1;
        let code: String = line.chars().filter(|c| !c.is_whitespace()).collect();
        if review {
            if ["window", "globalThis", "self"].iter().any(|obj| {
                code.contains(&format!("{obj}.amaterasDesktop"))
                    || code.contains(&format!("{obj}?.amaterasDesktop"))
            }) {
                hits.push(("direct desktop bridge", n));
            }
            if selectors(&code) {
                hits.push(("application markup selector", n));
            }
            continue;
        }
        if code.contains("eval(") || code.contains("newFunction(") {
            hits.push(("dynamic evaluation", n));
        }
        for (_, tail) in code
            .match_indices("import(")
            .map(|(i, m)| (i, &code[i + m.len()..]))
        {
            let spec = tail.split(')').next().unwrap_or_default();
            let name = spec.trim_matches(['\'', '"']);
            if !(spec.starts_with(['\'', '"'])
                && spec.ends_with(['\'', '"'])
                && ["@amateras/plugin-sdk", "react"].iter().any(|base| {
                    name == *base
                        || name.strip_prefix(*base).is_some_and(|s| {
                            s.starts_with('/')
                                && s.bytes()
                                    .all(|b| b.is_ascii_alphanumeric() || b"/_-".contains(&b))
                        })
                }))
            {
                hits.push(("unverified dynamic import", n));
            }
        }
        if code.contains("import") && (code.contains("://") || code.contains("data:")) {
            hits.push(("external import", n));
        }
        if code.contains("<script")
            || code.contains("createElement('script')")
            || code.contains("createElement(\"script\")")
        {
            hits.push(("script creation", n));
        }
        if (code.contains("document.") && selectors(&code))
            || (code.contains("observe(document.body,")
                && (code.contains("childList") || code.contains("subtree")))
        {
            hits.push(("application DOM access", n));
        }
        if code.contains("webview")
            && [
                "querySelector",
                "closest(",
                "getElementsByTagName(",
                "createElement(",
            ]
            .iter()
            .any(|s| code.contains(*s))
        {
            hits.push(("embedded view access", n));
        }
    }
    hits
}

pub fn desktop_surface_findings(source: &str) -> Vec<Hit> {
    collect(source, false)
}
pub fn desktop_review_findings(source: &str) -> Vec<Hit> {
    collect(source, true)
}

pub fn matches_markup_rules(value: &str) -> bool {
    matches!(value, "script injection")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn surface_paths_and_line_numbers() {
        assert!(!is_desktop_surface("other.js", false));
        assert!(is_desktop_surface("other.js", true));
        assert!(is_desktop_surface("desktop/src/widget.js", false));
        assert!(desktop_surface_findings("import('react')").is_empty());
        assert_eq!(
            desktop_surface_findings("/* comment\n */\n eval(x)"),
            [("dynamic evaluation", 3)]
        );
    }
}
