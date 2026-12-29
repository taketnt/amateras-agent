use super::deny_projection::{basename, executable, scan, Checked, UNKNOWN};
const OPTIONS: &[&str] = &[
    "--after-context",
    "--before-context",
    "--binary-files",
    "--context",
    "--directories",
    "--devices",
    "--exclude",
    "--exclude-dir",
    "--exclude-from",
    "--include",
    "--label",
    "--max-count",
    "--regexp",
    "--file",
];

/// All offsets index UTF-8 bytes. Do not mask any spans until the entire scan succeeds.
pub fn quoted_grep_pattern_spans(command: &str) -> Checked<Vec<(usize, usize)>> {
    let mut spans = Vec::new();
    for words in scan(command)? {
        let Some(start) = executable(&words)? else {
            continue;
        };
        if !matches!(
            basename(&words[start].text).to_ascii_lowercase().as_str(),
            "grep" | "egrep"
        ) {
            continue;
        }
        let args = &words[start + 1..];
        let mut i = 0;
        let mut options = true;
        let mut explicit = false;
        let mut pcre = false;
        let mut operand = None;
        let mut patterns = vec![];
        while let Some(w) = args.get(i) {
            let arg = w.text.as_str();
            if options && arg == "--" {
                options = false
            } else if options && arg.starts_with("--") {
                let name = arg.split_once('=').map_or(arg, |v| v.0);
                pcre |= name == "--perl-regexp";
                explicit |= matches!(name, "--regexp" | "--file");
                if OPTIONS.contains(&name) && !arg.contains('=') {
                    i += 1;
                    args.get(i).ok_or(UNKNOWN)?;
                }
                if name == "--regexp" {
                    patterns.push(i)
                }
            } else if options && arg.starts_with('-') && arg.len() > 1 {
                for (j, c) in arg.char_indices().skip(1) {
                    pcre |= c == 'P';
                    explicit |= matches!(c, 'e' | 'f');
                    if "ABCDdefm".contains(c) {
                        if j + 1 == arg.len() {
                            i += 1;
                            args.get(i).ok_or(UNKNOWN)?;
                        }
                        if c == 'e' {
                            patterns.push(i)
                        }
                        break;
                    }
                }
            } else if operand.is_none() {
                operand = Some(i)
            }
            i += 1;
        }
        if pcre {
            if !explicit {
                patterns.push(operand.ok_or(UNKNOWN)?)
            }
            for j in patterns {
                let w = &args[j];
                if w.quoted {
                    spans.push((w.start, w.end))
                }
            }
        }
    }
    Ok(spans)
}
pub fn grep_safe_detection_variant(command: &str) -> (String, bool) {
    let Ok(spans) = quoted_grep_pattern_spans(command) else {
        return (command.into(), true);
    };
    let mut result = command.to_owned();
    for (a, b) in spans {
        result.replace_range(a..b, &" ".repeat(b - a));
    }
    (result, false)
}
