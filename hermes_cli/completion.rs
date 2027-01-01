//! Generate static shell functions from the live argument registry, without invoking handlers.
use super::subcommands::{_registry, _shared::Parsed, completion};
use std::collections::BTreeMap;

type Tree = BTreeMap<String, BTreeMap<String, String>>;
const PROFILE_ACTIONS: &[&str] = &["use", "delete", "show", "alias", "rename", "export"];

fn clean(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_alphanumeric() || " -_./,".contains(*c))
        .take(60)
        .collect()
}

fn atom(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
}

fn walk(tree: &mut Tree, path: &str, spec: &serde_json::Value) -> String {
    let label = |item: &serde_json::Value| clean(item["help"].as_str().unwrap_or_default());
    let mut entries = BTreeMap::new();
    entries.insert("--help".into(), "Show help".into());
    entries.insert("-h".into(), "Show help".into());
    for arg in spec["args"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|arg| arg["hidden"] != true)
    {
        let choices: BTreeMap<_, _> = arg["choices"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(serde_json::Value::as_str)
            .filter(|s| *s != "telemetry" && (atom(s) || *s == "skills.sh"))
            .map(|v| (v.to_owned(), String::new()))
            .collect();
        let flags = arg["flags"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        if flags.is_empty() {
            entries.extend(choices);
            continue;
        }
        for flag in flags
            .iter()
            .filter_map(serde_json::Value::as_str)
            .filter(|s| atom(s) && s.starts_with('-'))
        {
            entries.insert(flag.into(), label(arg));
            if (arg["action"].is_null() || arg["action"] == "append")
                && (arg["n"].is_null() || arg["n"] == "1")
            {
                tree.insert(format!("{path} {flag}"), choices.clone());
            }
        }
    }
    for child in spec["children"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|c| c["hidden"] != true)
    {
        if let Some(name) = child["name"].as_str().filter(|s| atom(s)) {
            let description = walk(tree, &format!("{path} {name}"), child);
            entries.insert(name.into(), description);
        }
    }
    tree.insert(path.into(), entries);
    label(spec)
}

/// Only literal option names from the registry are embedded in shell code.
fn value_cases(tree: &Tree) -> String {
    tree.keys()
        .filter(|path| path.contains(" -"))
        .map(|s| format!("'{s}'"))
        .collect::<Vec<_>>()
        .join("|")
}

fn registry() -> Tree {
    let mut tree = Tree::new();
    let mut top = BTreeMap::new();
    for &(name, _) in _registry::BUILTINS {
        if atom(name) {
            if let Some(spec) = _registry::definition(name) {
                top.insert(name.into(), walk(&mut tree, name, spec));
            }
        }
    }
    for flag in ["-p", "--profile", "-h", "--help", "-V", "--version"] {
        top.insert(flag.to_owned(), String::new());
    }
    tree.insert(String::new(), top);
    tree
}

fn profile_path(path: &str) -> bool {
    path.strip_prefix("profile ")
        .is_some_and(|s| PROFILE_ACTIONS.contains(&s))
}

pub fn generate_bash() -> String {
    let mut out = String::from(
        r#"# Amateras bash completion
_amateras_completion() {
    local cur="${COMP_WORDS[COMP_CWORD]}" prev="${COMP_WORDS[COMP_CWORD-1]}"
    local route='' root="${AMATERAS_HOME:-$HOME/.amateras}" word i item dir names=0
    local -a candidates
    COMPREPLY=()
    for ((i=1; i<COMP_CWORD; i++)); do
        word="${COMP_WORDS[i]}"
        case "$route $word" in
            @value_cases@)
                if ((i+1 == COMP_CWORD)); then route="$route $word"; break; fi
                ((i+=1)); continue ;;
        esac
        case "$word" in
            -p|--profile) ((i+=1)); continue ;;
            -*) continue ;;
        esac
        route="${route:+$route }$word"
    done
    case "$route" in
"#,
    );
    let tree = registry();
    out = out.replace("@value_cases@", &value_cases(&tree));
    for (path, entries) in tree {
        let words = entries.keys().cloned().collect::<Vec<_>>().join(" ");
        let profiles = if profile_path(&path) { "; names=1" } else { "" };
        out.push_str(&format!(
            "        '{path}') candidates=({words}){profiles} ;;\n"
        ));
    }
    out.push_str(r#"    esac
    if [[ "$prev" == -p || "$prev" == --profile ]]; then
        names=1
        candidates=()
    fi
    if ((names)); then
        candidates+=(default)
        for dir in "$root"/profiles/*; do
            [[ -d "$dir" && ! -L "$dir" ]] || continue
            item="${dir##*/}"
            [[ "$item" =~ ^[a-zA-Z0-9][a-zA-Z0-9_-]*$ && "$item" != default ]] && candidates+=("$item")
        done
    fi
    for item in "${candidates[@]}"; do
        [[ "$item" == "$cur"* ]] && COMPREPLY+=("$item")
    done
    return 0
}
complete -F _amateras_completion amateras
"#);
    out
}

pub fn generate_zsh() -> String {
    let mut out = String::from(
        r#"#compdef amateras
_amateras() {
    local route='' root="${AMATERAS_HOME:-$HOME/.amateras}" word dir item
    local -a candidates
    local -i i names=0
    for ((i=2; i<CURRENT; i++)); do
        word="$words[i]"
        case "$route $word" in
            @value_cases@)
                if ((i+1 == CURRENT)); then route="$route $word"; break; fi
                ((i+=1)); continue ;;
        esac
        case "$word" in
            -p|--profile) ((i+=1)); continue ;;
            -*) continue ;;
        esac
        route="${route:+$route }$word"
    done
    case "$route" in
"#,
    );
    let tree = registry();
    out = out.replace("@value_cases@", &value_cases(&tree));
    for (path, entries) in tree {
        let words = entries
            .iter()
            .map(|(name, help)| format!("'{name}:{help}'"))
            .collect::<Vec<_>>()
            .join(" ");
        let profiles = if profile_path(&path) { "; names=1" } else { "" };
        out.push_str(&format!(
            "        '{path}') candidates=({words}){profiles} ;;\n"
        ));
    }
    out.push_str(r#"    esac
    if [[ "$words[CURRENT-1]" == -p || "$words[CURRENT-1]" == --profile ]]; then
        names=1
        candidates=()
    fi
    if ((names)); then
        candidates+=('default:Default profile')
        for dir in "$root"/profiles/*(N/); do
            item="${dir:t}"
            [[ "$item" =~ '^[a-zA-Z0-9][a-zA-Z0-9_-]*$' && "$item" != default ]] && candidates+=("${item}:Profile")
        done
    fi
    _describe 'amateras' candidates
}
compdef _amateras amateras
"#);
    out
}

pub fn generate_fish() -> String {
    let mut out = String::from(
        r#"# Amateras fish completion
function __amateras_profiles
    set -l root "$HOME/.amateras"
    if set -q AMATERAS_HOME; and test -n "$AMATERAS_HOME"
        set root "$AMATERAS_HOME"
    end
    echo default
    for dir in "$root"/profiles/*
        test -d "$dir"; and not test -L "$dir"; or continue
        set -l item (string replace -r '^.*/' '' -- "$dir")
        string match -qr '^[a-zA-Z0-9][a-zA-Z0-9_-]*$' -- "$item"; and test "$item" != default; and echo "$item"
    end
end
function __amateras_candidates
    set -l tokens (commandline -opc)
    set -l route
    set -l skip 0
    set -l pending
    for word in $tokens[2..-1]
        if test $skip = 1
            set skip 0
            continue
        end
        if test -n "$pending"
            set pending
            continue
        end
        set -l option (string join ' ' -- $route "$word")
        switch "$option"
            case @value_cases@
                set pending "$word"
                continue
        end
        switch "$word"
            case '-p' '--profile'
                set skip 1
            case '-*'
                continue
            case '*'
                set -a route "$word"
        end
    end
    if test $skip = 1
        __amateras_profiles
        return
    end
    if test -n "$pending"
        set -a route "$pending"
    end
    set -l key ''
    if test (count $route) -gt 0
        set key (string join ' ' -- $route)
    end
    switch "$key"
"#,
    );
    let tree = registry();
    out = out.replace("@value_cases@", &value_cases(&tree).replace('|', " "));
    for (path, entries) in tree {
        out.push_str(&format!("        case '{path}'\n"));
        if profile_path(&path) {
            out.push_str("            __amateras_profiles\n");
        }
        for (name, help) in entries {
            out.push_str(&format!(
                "            printf '%s\\t%s\\n' '{name}' '{help}'\n"
            ));
        }
    }
    out.push_str("    end\nend\ncomplete -c amateras -f -a '(__amateras_candidates)'\n");
    out
}

pub fn run(words: &[&str]) -> Result<String, (i32, String)> {
    let argv: Vec<_> = std::iter::once("completion")
        .chain(words.iter().copied())
        .collect();
    match completion::parse(&argv).map_err(|err| (2, err))? {
        Parsed::Help(help) => Ok(help),
        Parsed::Args(args) => match args["shell"].as_str() {
            Some("bash") => Ok(generate_bash()),
            Some("zsh") => Ok(generate_zsh()),
            Some("fish") => Ok(generate_fish()),
            _ => Err((2, "Expected bash, zsh or fish".into())),
        },
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Info {
        help => "",
    }
}

crate::native::inputs::required! {
    Info {
        flags,
        subcommands,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Sinfo {
        help => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn structured_value_candidates() {
        let tree = registry();
        let options = &tree["skills browse --source"];
        assert!(options.contains_key("official") && options.contains_key("skills.sh"));
        assert!(!tree["skills browse"].contains_key("SOURCE"));
        for (name, _) in _registry::BUILTINS {
            assert_eq!(_registry::definition(name).unwrap()["name"], *name);
        }
        assert!(_registry::definition("missing").is_none());
        assert!(_registry::command_help(&["backup"])
            .unwrap()
            .contains("--keep N"));
        assert!(_registry::command_help(&["gateway"]).is_ok());
    }

    #[test]
    fn completion_ignores_hidden_and_unsafe_values() {
        let spec = serde_json::json!({"args":[{"flags":["--hidden"],"hidden":true},
        {"flags":["--kind"],"choices":["ok","$(touch)","telemetry"]}],"children":[{"name":"unsafe;"}]});
        let mut tree = Tree::new();
        walk(&mut tree, "root", &spec);
        assert!(!tree["root"].contains_key("--hidden"));
        assert_eq!(tree["root --kind"].keys().collect::<Vec<_>>(), ["ok"]);
        assert_eq!(tree.len(), 2);
        assert!(!generate_fish().contains("@value_cases@"));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn generated_shell_candidates() {
        use std::{
            io::Write,
            process::{Command, Stdio},
        };
        for (shell, args, script, exercise) in [
            (
                "/bin/bash",
                vec!["--noprofile", "--norc"],
                generate_bash(),
                r#"
COMP_WORDS=(amateras skills browse --source off)
COMP_CWORD=4
_amateras_completion
[[ "${COMPREPLY[*]}" == official ]] || exit 41
COMP_WORDS=(amateras skills browse --source official --pa)
COMP_CWORD=5
_amateras_completion
[[ "${COMPREPLY[*]}" == --page ]] || exit 42
"#,
            ),
            (
                "/bin/zsh",
                vec!["-f"],
                generate_zsh(),
                r#"
_describe() { print -r -- "${candidates[*]}" }
words=(amateras skills browse --source off)
CURRENT=5
[[ "$(_amateras)" == *official* ]] || exit 43
words=(amateras skills browse --source official --pa)
CURRENT=6
[[ "$(_amateras)" == *--page* ]] || exit 44
"#,
            ),
        ] {
            let mut child = Command::new(shell)
                .args(args)
                .env_clear()
                .stdin(Stdio::piped())
                .spawn()
                .unwrap();
            writeln!(
                child.stdin.take().unwrap(),
                "compdef() {{ :; }}\n{script}\n{exercise}"
            )
            .unwrap();
            let result = child.wait().unwrap();
            assert!(result.success(), "{shell} {result}");
        }
    }
    #[test]
    fn registry_includes_nested_options() {
        let tree = registry();
        assert!(tree[""].contains_key("cron"));
        assert!(tree["cron"].contains_key("create"));
        assert!(
            tree["cron create"].contains_key("--schedule")
                || tree["cron create"].contains_key("--paused")
        );
        assert!(!tree["cron"].contains_key("add"));
    }

    #[test]
    fn shell_names_defaults_and_help() {
        assert_eq!(run(&[]).unwrap(), generate_bash());
        assert!(run(&["--help"]).unwrap().contains("completion"));
        assert_eq!(run(&["other"]).unwrap_err().0, 2);
        for shell in ["bash", "zsh", "fish"] {
            let script = run(&[shell]).unwrap();
            assert!(script.contains("AMATERAS_HOME"));
            assert!(script.contains("cron create"));
            assert!(!script.contains(".hermes"));
        }
    }

    #[test]
    fn excludes_shell_syntax() {
        assert_eq!(clean("test '$()'\n"), "test ");
        assert!(!atom("x;echo"));
    }
}
