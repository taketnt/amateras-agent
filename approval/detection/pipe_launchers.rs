//! Prefix parsing for executables behind shell launchers. No process is started.
use super::wrappers::{base, segments, Incomplete};

pub(crate) fn options(name: &str) -> Option<(&'static str, &'static str)> {
    Some(match name{
        "sudo"|"sudoedit"=>("ugUCDhpRrtTac","user group other-user close-from chdir host prompt role type command-timeout chroot auth-type login-class"),
        "doas"=>("uC",""),
        "env"=>("uCaS","unset chdir argv0 split-string"),
        "exec"=>("a",""),
        "nice"=>("n","adjustment"),
        "time"=>("fo","format output"),
        "timeout"=>("sk","signal kill-after"),
        "stdbuf"=>("ioe","input output error"),
        "ionice"=>("cnpPu","class classdata pid pgid uid"),
        "flock"=>("wE","wait timeout conflict-exit-code"),
        "prlimit"=>("po","pid output"),
        "screen"=>("ScehpstT",""),
        "xargs"=>("adEILnPs","arg-file delimiter max-args max-procs max-chars process-slot-var"),
        "command"|"builtin"|"nohup"|"busybox"|"toybox"|"setsid"|"unbuffer"=>("",""),
        _=>return None
    })
}
pub(crate) fn assignment(w: &str) -> bool {
    w.split_once('=').is_some_and(|(key, _)| {
        !key.is_empty()
            && !key.as_bytes()[0].is_ascii_digit()
            && key.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
    })
}
pub(crate) fn option_takes_next(name: &str, w: &str) -> Result<bool, Incomplete> {
    let (letters, long) = options(name).ok_or(Incomplete)?;
    if let Some(opt) = w.strip_prefix("--") {
        if opt.contains('=') {
            return Ok(false);
        }
        if long.split_whitespace().any(|s| s == opt) {
            return Ok(true);
        }
        if long.split_whitespace().any(|s| s.starts_with(opt)) {
            return Err(Incomplete);
        }
        return Ok(false);
    }
    for (i, c) in w.char_indices().skip(1) {
        if letters.contains(c) {
            return Ok(i + c.len_utf8() == w.len());
        }
    }
    Ok(false)
}
pub(crate) fn shell(n: &str) -> bool {
    matches!(
        n,
        "sh" | "bash"
            | "dash"
            | "ksh"
            | "zsh"
            | "fish"
            | "ash"
            | "csh"
            | "tcsh"
            | "pwsh"
            | "powershell"
            | "cmd"
    )
}
pub fn interpreter(n: &str) -> bool {
    shell(n)
        || matches!(
            n,
            "node"
                | "nodejs"
                | "ruby"
                | "perl"
                | "php"
                | "source"
                | "."
                | "eval"
                | "call"
                | "iex"
                | "invoke-expression"
                | "osascript"
        )
        || n.strip_prefix("python")
            .is_some_and(|s| s.bytes().all(|v| v.is_ascii_digit() || v == b'.'))
}
fn duration(s: &str) -> bool {
    let value = s.strip_suffix(['s', 'm', 'h', 'd']).unwrap_or(s);
    s == "infinity"
        || value
            .parse::<f64>()
            .is_ok_and(|v| v.is_finite() && v >= 0.0)
}
/// Return each wrapper position followed by the executable, or no positions
/// for an unambiguous information-only query.
pub fn launcher_chain(words: &[String]) -> Result<Vec<usize>, Incomplete> {
    let mut chain = Vec::new();
    let mut i = 0;
    while i < words.len() {
        let w = &words[i];
        if assignment(w)
            || matches!(
                w.as_str(),
                "!" | "then" | "do" | "else" | "if" | "elif" | "while" | "until"
            )
        {
            i += 1;
            continue;
        }
        if matches!(w.as_str(), ">" | ">>" | "<") {
            i += 2;
            continue;
        }
        if w.is_empty() || chain.len() >= 32 || w.contains(['*', '?', '[', ']', '%', '$']) {
            return Err(Incomplete);
        }
        let name = base(w);
        chain.push(i);
        if options(&name).is_none() || name == "sudoedit" {
            return Ok(chain);
        }
        i += 1;
        while let Some(flag) = words.get(i) {
            if flag == "--" {
                i += 1;
                break;
            }
            if flag == "-" || !flag.starts_with('-') {
                break;
            }
            if (name == "command" && matches!(flag.as_str(), "-v" | "-V"))
                || (name == "sudo"
                    && matches!(flag.as_str(), "-l" | "--list" | "-v" | "--validate"))
            {
                return Ok(vec![]);
            }
            if (name == "env" && (flag.starts_with("-S") || flag.starts_with("--split-string")))
                || (name == "flock" && (flag.starts_with("-c") || flag.starts_with("--command")))
            {
                return Ok(chain);
            }
            let next = option_takes_next(&name, flag)?;
            i += if next { 2 } else { 1 };
            if i > words.len() {
                return Err(Incomplete);
            }
        }
        if name == "flock" {
            i += 1;
        }
        if name == "timeout" {
            if !words.get(i).is_some_and(|s| duration(s)) {
                return Err(Incomplete);
            }
            i += 1;
        }
        if i == words.len() && matches!(name.as_str(), "env" | "sudo" | "xargs" | "command") {
            return Ok(chain);
        }
    }
    if chain.is_empty() && !words.is_empty() {
        Ok(chain)
    } else {
        Err(Incomplete)
    }
}
pub fn requires_review(command: &str) -> bool {
    segments(command)
        .map(|parts| parts.iter().any(|p| p.piped && interpreter(&p.program())))
        .unwrap_or(true)
}
