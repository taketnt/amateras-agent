use super::{
    deny_projection::{Checked, UNKNOWN},
    git_options::git_subcommand,
};
use std::collections::BTreeSet;
pub const OUTPUT_OPTION_TOOLS: &[&str] = &["curl", "wget", "sort", "tar", "unzip", "git"];
struct Grammar {
    out: &'static [(&'static str, bool)],
    values: &'static [&'static str],
    needs: &'static [&'static str],
    off: &'static [&'static str],
}
pub fn output_operands(tool: &str, args: &[String]) -> Checked<Vec<(String, bool)>> {
    if !OUTPUT_OPTION_TOOLS.contains(&tool) {
        return Ok(vec![]);
    }
    let (key, args) = if tool == "git" {
        let Some(index) = git_subcommand(args)? else {
            return Ok(vec![]);
        };
        let name = match args[index].as_str() {
            "diff" | "log" | "show" | "whatchanged" | "reflog" | "stash" | "shortlog"
            | "range-diff" | "diff-tree" | "diff-index" | "diff-files" => "diff",
            "archive" => "archive",
            "format-patch" => "format-patch",
            _ => return Ok(vec![]),
        };
        (name, &args[index + 1..])
    } else {
        (tool, args)
    };
    let grammar = match key {
        "curl" => Grammar {
            out: &[
                ("o", false),
                ("D", false),
                ("c", false),
                ("--output", false),
                ("--dump-header", false),
                ("--cookie-jar", false),
                ("--output-dir", true),
                ("--trace", false),
                ("--trace-ascii", false),
                ("--stderr", false),
                ("--libcurl", false),
            ],
            values: &[
                "A",
                "b",
                "C",
                "d",
                "e",
                "E",
                "F",
                "H",
                "K",
                "m",
                "P",
                "Q",
                "r",
                "T",
                "u",
                "U",
                "w",
                "x",
                "X",
                "y",
                "Y",
                "z",
                "t",
                "--header",
                "--data",
                "--data-raw",
                "--data-binary",
                "--data-urlencode",
                "--form",
                "--user-agent",
                "--user",
                "--request",
                "--url",
                "--cookie",
                "--config",
                "--referer",
                "--upload-file",
                "--max-time",
                "--connect-timeout",
                "--proxy",
                "--retry",
                "--range",
                "--write-out",
                "--json",
                "--cert",
                "--key",
                "--cacert",
                "--resolve",
            ],
            needs: &["o", "O", "--output", "--remote-name", "--remote-name-all"],
            off: &[],
        },
        "wget" => Grammar {
            out: &[
                ("O", false),
                ("o", false),
                ("a", false),
                ("P", true),
                ("--output-document", false),
                ("--output-file", false),
                ("--append-output", false),
                ("--directory-prefix", true),
            ],
            values: &[
                "i",
                "B",
                "e",
                "t",
                "T",
                "w",
                "Q",
                "U",
                "l",
                "A",
                "R",
                "D",
                "I",
                "X",
                "--input-file",
                "--header",
                "--user-agent",
                "--tries",
                "--timeout",
                "--wait",
                "--level",
                "--accept",
                "--reject",
                "--domains",
                "--execute",
                "--user",
                "--password",
                "--post-data",
                "--post-file",
                "--body-data",
                "--method",
            ],
            needs: &[],
            off: &["O", "--output-document", "--spider"],
        },
        "sort" => Grammar {
            out: &[("o", false), ("--output", false)],
            values: &[
                "t",
                "k",
                "S",
                "T",
                "--field-separator",
                "--key",
                "--buffer-size",
                "--temporary-directory",
                "--files0-from",
                "--parallel",
                "--batch-size",
                "--compress-program",
                "--random-source",
                "--sort",
            ],
            needs: &[],
            off: &[],
        },
        "tar" => Grammar {
            out: &[("C", true), ("--directory", true)],
            values: &[
                "f",
                "b",
                "T",
                "X",
                "g",
                "K",
                "N",
                "V",
                "H",
                "I",
                "--file",
                "--files-from",
                "--exclude-from",
                "--listed-incremental",
                "--starting-file",
                "--newer",
                "--label",
                "--format",
                "--use-compress-program",
            ],
            needs: &["x", "--extract", "--get"],
            off: &["O", "--to-stdout"],
        },
        "unzip" => Grammar {
            out: &[("d", true)],
            values: &["P"],
            needs: &[],
            off: &["l", "p", "t", "v", "z", "Z"],
        },
        "diff" => Grammar {
            out: &[("--output", false)],
            values: &[
                "n",
                "S",
                "G",
                "O",
                "L",
                "--author",
                "--committer",
                "--grep",
                "--since",
                "--until",
                "--after",
                "--before",
                "--max-count",
                "--skip",
            ],
            needs: &[],
            off: &[],
        },
        "archive" => Grammar {
            out: &[("o", false), ("--output", false)],
            values: &["--format", "--prefix", "--remote", "--exec", "--add-file"],
            needs: &[],
            off: &[],
        },
        "format-patch" => Grammar {
            out: &[("o", true), ("--output-directory", true)],
            values: &[
                "v",
                "S",
                "G",
                "O",
                "L",
                "--start-number",
                "--subject-prefix",
                "--suffix",
                "--signature",
                "--to",
                "--cc",
                "--in-reply-to",
                "--reroll-count",
            ],
            needs: &[],
            off: &["--stdout"],
        },
        _ => return Ok(vec![]),
    };
    let mut seen = BTreeSet::new();
    let mut found = vec![];
    let mut i = 0;
    while let Some(arg) = args.get(i) {
        let bundled = i == 0 && key == "tar" && !arg.starts_with('-');
        i += 1;
        if arg == "--" {
            break;
        }
        let long = arg.starts_with("--");
        if !long && !bundled && (!arg.starts_with('-') || arg == "-") {
            continue;
        }
        let cluster = if long || bundled {
            arg.as_str()
        } else {
            &arg[1..]
        };
        for (j, ch) in cluster.char_indices() {
            let (name, attached) = if long {
                arg.split_once('=')
                    .map_or((arg.as_str(), None), |(k, v)| (k, Some(v)))
            } else {
                let end = j + ch.len_utf8();
                (
                    &cluster[j..end],
                    (!bundled && end < cluster.len()).then_some(&cluster[end..]),
                )
            };
            seen.insert(name);
            let output = grammar.out.iter().find(|(k, _)| *k == name);
            if output.is_some() || grammar.values.contains(&name) {
                let value = match attached {
                    Some(v) => v,
                    None => {
                        i += 1;
                        args.get(i - 1).ok_or(UNKNOWN)?.as_str()
                    }
                };
                if let Some((_, dir)) = output {
                    if value.is_empty() {
                        return Err(UNKNOWN);
                    }
                    found.push((value.to_string(), *dir));
                }
                if !bundled {
                    break;
                }
            }
            if long {
                break;
            }
        }
    }
    if grammar.off.iter().any(|k| seen.contains(*k))
        || (!grammar.needs.is_empty() && !grammar.needs.iter().any(|k| seen.contains(*k)))
    {
        found.retain(|(_, dir)| !*dir);
    }
    Ok(found)
}
