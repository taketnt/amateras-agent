use super::deny_projection::{Checked, UNKNOWN};
pub const GIT_GLOBAL_OPTIONS_WITH_VALUE: &[&str] = &[
    "-C",
    "-c",
    "--git-dir",
    "--work-tree",
    "--namespace",
    "--exec-path",
    "--super-prefix",
    "--config-env",
    "--attr-source",
];
pub fn git_subcommand(args: &[String]) -> Checked<Option<usize>> {
    let mut i = 0;
    while let Some(arg) = args.get(i) {
        let a = arg.as_str();
        if a == "--" {
            i += 1;
            break;
        }
        if !a.starts_with('-') {
            break;
        }
        if GIT_GLOBAL_OPTIONS_WITH_VALUE.contains(&a) {
            i += 2;
            if i > args.len() {
                return Err(UNKNOWN);
            }
            continue;
        }
        if !matches!(
            a,
            "--no-pager"
                | "--paginate"
                | "--bare"
                | "--no-replace-objects"
                | "--no-lazy-fetch"
                | "--no-optional-locks"
                | "--no-advice"
                | "--literal-pathspecs"
                | "--glob-pathspecs"
                | "--noglob-pathspecs"
                | "--icase-pathspecs"
                | "--html-path"
                | "--man-path"
                | "--info-path"
                | "--version"
                | "--help"
                | "-p"
                | "-P"
                | "-v"
                | "-h"
        ) && !a.starts_with("-C")
            && !a.starts_with("-c")
            && !a
                .split_once('=')
                .is_some_and(|(k, _)| GIT_GLOBAL_OPTIONS_WITH_VALUE.contains(&k))
        {
            return Err(UNKNOWN);
        }
        i += 1;
    }
    Ok((i < args.len()).then_some(i))
}
pub fn join_escaped_word_chars(command: &str) -> String {
    let mut out = String::new();
    let mut chars = command.chars().peekable();
    let mut quote = None;
    while let Some(v) = chars.next() {
        if v == '\\' {
            if let Some(&next) = chars.peek() {
                if ";&|".contains(next) || (quote != Some('\'') && " \t\"'\x60".contains(next)) {
                    chars.next();
                    out.push('_');
                    continue;
                }
                if quote != Some('\'') {
                    out.push(v);
                    out.push(next);
                    chars.next();
                    continue;
                }
            }
        }
        if quote == Some(v) {
            quote = None
        } else if quote.is_none() && matches!(v, '\'' | '"') {
            quote = Some(v)
        }
        out.push(v)
    }
    out
}

pub const GIT_SUBST_DEPTH: usize = 4;
