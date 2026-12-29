//! Detect a fetched stream or a previously written download reaching an
//! interpreter. Only inspect the command text. No file or network access.
use super::{
    pipe_launchers::{interpreter, shell},
    wrappers::{base, segments, Incomplete},
};
use std::collections::HashSet;
fn basename(path: &str) -> &str {
    path.trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("")
}
fn add_target(targets: &mut HashSet<String>, path: &str) -> Result<(), Incomplete> {
    if path == "-" || path == "/dev/null" {
        return Ok(());
    }
    let name = basename(path);
    if name.is_empty() || name.contains(['*', '?', '%', '$']) {
        return Err(Incomplete);
    }
    targets.insert(name.to_string());
    Ok(())
}
fn collect(name: &str, args: &[String], targets: &mut HashSet<String>) -> Result<(), Incomplete> {
    let mut remote_name = name == "wget";
    let mut explicit = false;
    let mut i = 0;
    while let Some(w) = args.get(i) {
        let value = match w.as_str() {
            ">" | ">>" | "--output" | "--output-document" => {
                i += 1;
                Some(args.get(i).ok_or(Incomplete)?.as_str())
            }
            "--remote-name" | "--remote-name-all" => {
                remote_name = true;
                None
            }
            v if v.starts_with("--output=") || v.starts_with("--output-document=") => {
                v.split_once('=').map(|x| x.1)
            }
            v if v.starts_with('-') && !v.starts_with("--") => {
                let mut value = None;
                for (j, letter) in v.char_indices().skip(1) {
                    if letter == 'O' && name == "curl" {
                        remote_name = true
                    }
                    if (letter == 'o' && name == "curl") || (letter == 'O' && name == "wget") {
                        let rest = &v[j + 1..];
                        value = Some(if rest.is_empty() {
                            i += 1;
                            args.get(i).ok_or(Incomplete)?.as_str()
                        } else {
                            rest
                        });
                        break;
                    }
                }
                value
            }
            _ => None,
        };
        if let Some(path) = value {
            explicit = true;
            add_target(targets, path)?;
        }
        i += 1;
    }
    if remote_name && (!explicit || name == "curl") {
        for url in args.iter().filter(|w| w.contains("://")) {
            let path = url.split(['?', '#']).next().unwrap_or_default();
            if let Some((_, rest)) = path.split_once("://") {
                if rest.contains('/') && !rest.ends_with('/') {
                    add_target(targets, rest)?;
                } else if name == "wget" {
                    targets.insert("index.html".into());
                } else {
                    return Err(Incomplete);
                }
            }
        }
    }
    Ok(())
}
fn check_only(tool: &str, args: &[String]) -> bool {
    let mut any = false;
    for flag in args.iter().take_while(|a| a.starts_with('-')) {
        let ok = if shell(tool) {
            !matches!(tool, "cmd" | "pwsh" | "powershell")
                && flag.contains('n')
                && flag[1..].bytes().all(|c| matches!(c, b'v' | b'x' | b'n'))
        } else {
            match tool {
                "ruby" => flag.contains('c') && flag[1..].bytes().all(|c| matches!(c, b'w' | b'c')),
                "node" | "nodejs" => matches!(flag.as_str(), "-c" | "--check"),
                "php" => flag == "-l",
                _ => false,
            }
        };
        if !ok {
            return false;
        }
        any = true;
    }
    any
}
pub fn download_then_run(command: &str) -> Result<bool, Incomplete> {
    let mut targets = HashSet::new();
    let mut stream = false;
    for s in segments(command)? {
        let name = s.program();
        let args = s.args();
        let incoming = s.piped && stream;
        if let Some(&i) = s.chain.last() {
            if targets.contains(basename(&s.words[i])) {
                return Ok(true);
            }
        }
        if matches!(name.as_str(), "curl" | "wget") {
            collect(&name, args, &mut targets)?;
            stream = true;
            continue;
        }
        let mentions = args.iter().any(|w| targets.contains(basename(w)));
        if interpreter(&name) && (incoming || mentions) && !check_only(&name, args) {
            return Ok(true);
        }
        if (incoming || mentions)
            && matches!(
                name.as_str(),
                "su" | "runuser" | "ssh" | "parallel" | "xargs"
            )
        {
            return Err(Incomplete);
        }
        if incoming && s.chain.iter().any(|i| base(&s.words[*i]) == "xargs") {
            return Ok(true);
        }
        if matches!(name.as_str(), "ssh" | "parallel" | "watch")
            && args
                .iter()
                .any(|v| v.contains("curl") || v.contains("wget"))
        {
            return Err(Incomplete);
        }
        stream = incoming
            || (mentions
                && matches!(
                    name.as_str(),
                    "cat" | "type" | "get-content" | "gc" | "more" | "head" | "tail"
                ));
        if stream {
            for pair in args.windows(2) {
                if matches!(pair[0].as_str(), ">" | ">>") {
                    add_target(&mut targets, &pair[1])?;
                }
            }
        }
    }
    Ok(false)
}
pub fn requires_review(command: &str) -> bool {
    download_then_run(command).unwrap_or(true)
}
