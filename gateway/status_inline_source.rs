//! Conservative status-only argv recognition. Never evaluate launcher text or infer ownership from argv alone.
use super::status_launcher::launcher_matches;
use std::collections::BTreeSet;

pub fn inline_source_flag_index(tokens: &[String]) -> Option<usize> {
    let mut i = 1;
    while let Some(arg) = tokens.get(i) {
        if arg == "--" || arg == "-" || !arg.starts_with('-') {
            return None;
        }
        if matches!(arg.as_str(), "--check-hash-based-pycs" | "--jit") {
            i += 2;
            continue;
        }
        if arg.starts_with("--") {
            i += 1;
            continue;
        }
        for (offset, letter) in arg.char_indices().skip(1) {
            if letter == 'c' {
                return Some(i);
            }
            if matches!(letter, 'Q' | 'W' | 'X') {
                if offset + 1 == arg.len() {
                    i += 1
                }
                break;
            }
        }
        i += 1;
    }
    None
}
pub fn command_line_runs_inline_source(tokens: &[String]) -> bool {
    inline_source_flag_index(tokens).is_some()
}
fn quoted(value: &str) -> Option<&str> {
    let value = value.trim();
    let q = value.chars().next()?;
    if !matches!(q, '\'' | '"') {
        return None;
    }
    let text = value.strip_prefix(q)?.strip_suffix(q)?;
    if text.contains(['\'', '"']) || text.chars().any(char::is_control) {
        return None;
    }
    Some(text)
}
fn identifier(text: &str) -> bool {
    text.split('.')
        .all(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'))
}
fn bootstrap_entry(source: &str, args: &[String]) -> Option<Vec<String>> {
    let source = source.trim();
    let mut argv = args.to_vec();
    if let Some((_, assignment)) = source.split_once("sys.argv") {
        if let Some(value) = assignment.trim_start().strip_prefix('=') {
            let value = value.trim_start().strip_prefix('[')?.split_once(']')?.0;
            let items = value
                .split(',')
                .map(|item| quoted(item).map(str::to_owned))
                .collect::<Option<Vec<_>>>()?;
            argv = items.into_iter().skip(1).collect()
        }
    }
    let mut entry = Vec::new();
    if source.starts_with("import os, sys, runpy;")
        || source.starts_with("import sys, runpy; sys.path.insert(")
    {
        let (_, call) = source.rsplit_once("runpy.")?;
        let module = call.starts_with("run_module(");
        let values = call
            .strip_prefix("run_module(")
            .or_else(|| call.strip_prefix("run_path("))?
            .strip_suffix(')')?;
        let (target, options) = values.split_once(',')?;
        let target = quoted(target)?;
        let options = options
            .split_whitespace()
            .collect::<String>()
            .replace('\'', "\"");
        let expected = if module {
            "run_name=\"__main__\",alter_sys=True"
        } else {
            "run_name=\"__main__\""
        };
        if options != expected || target.is_empty() || module && !identifier(target) {
            return None;
        }
        if module {
            entry.push("-m".into())
        }
        entry.push(target.into());
    } else if source.starts_with("import os, re, sys")
        || source.starts_with("import os, site, sys;")
    {
        let (_, tail) = source.rsplit_once("from ")?;
        let (module, statement) = tail.split_once(" import ")?;
        let func = statement
            .split(|c: char| c.is_whitespace() || c == ';')
            .next()?;
        if !identifier(module)
            || !identifier(func)
            || !statement
                .trim_end()
                .ends_with(&format!("sys.exit({func}())"))
        {
            return None;
        }
        entry.push("-m".into());
        if argv.len() > 1 && argv[0] == "--run-module" {
            if !identifier(&argv[1]) {
                return None;
            }
            argv.remove(0);
        } else {
            entry.push(module.into())
        }
    } else {
        return None;
    }
    entry.extend(argv);
    Some(entry)
}
pub fn inline_bootstrap_argv(tokens: &[String]) -> Option<Vec<String>> {
    let start = inline_source_flag_index(tokens)?;
    if !tokens[start].ends_with('c') {
        return None;
    }
    let mut source = String::new();
    for end in start + 1..tokens.len() {
        if !source.is_empty() {
            source.push(' ')
        }
        source.push_str(&tokens[end]);
        if source.len() > 65536 {
            return None;
        }
        if source.trim_end().ends_with(')') {
            if let Some(mut resolved) = bootstrap_entry(&source, &tokens[end + 1..]) {
                resolved.insert(0, tokens[0].clone());
                return Some(resolved);
            }
        }
    }
    None
}
pub fn recognizable_launcher(tokens: &[String], names: &BTreeSet<String>) -> bool {
    if launcher_matches(tokens, names) {
        return true;
    }
    let Some(argv) = inline_bootstrap_argv(tokens) else {
        return false;
    };
    if argv.get(1).is_some_and(|s| s == "-m") {
        return argv.get(2).is_some_and(|s| {
            matches!(
                s.as_str(),
                "amateras_cli.main" | "amateras_cli" | "amateras"
            )
        });
    }
    launcher_matches(&argv[1..], names)
}

crate::native::patterns::compiled!(ASSIGNED_ARGV_PATTERN, r#"\bsys\.argv\s*=\s*\[(.*?)\]\s*;"#);

crate::native::inputs::required! {
    Launcher {
        target,
    }
    Match {
        target,
    }
    Wrapped {
        b64,
    }
}
