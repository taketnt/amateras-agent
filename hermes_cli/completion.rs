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

fn walk(tree: &mut Tree, path: &str) -> String {
    let mut argv: Vec<_> = path.split_whitespace().collect();
    if argv.len() > 12 {
        return String::new();
    }
    argv.push("--help");
    let Ok(Parsed::Help(help)) = _registry::parse(&argv) else {
        return String::new();
    };
    let mut lines = help.lines();
    let usage = lines.next().unwrap_or("");
    let mut entries = BTreeMap::new();
    for token in usage.split_ascii_whitespace() {
        for flag in token.trim_matches(['[', ']']).split('/') {
            if atom(flag) && flag.starts_with('-') {
                entries.insert(flag.to_owned(), String::new());
            }
        }
    }
    entries.insert("--help".to_owned(), "Show help".to_owned());
    let mut description = String::new();
    for line in lines {
        if usage.ends_with(" <action>") && line.starts_with("  ") {
            let name = line.split_whitespace().next().unwrap_or("");
            if atom(name) && !name.starts_with('-') {
                let child = format!("{path} {name}");
                let label = walk(tree, &child);
                entries.insert(name.to_owned(), label);
            }
        } else if description.is_empty() {
            description = clean(line);
        }
    }
    if path == "completion" {
        for shell in ["bash", "zsh", "fish"] {
            entries.insert(shell.into(), String::new());
        }
    }
    tree.insert(path.to_owned(), entries);
    description
}

fn registry() -> Tree {
    let mut tree = Tree::new();
    let mut top = BTreeMap::new();
    for &(name, _) in _registry::BUILTINS {
        if atom(name) {
            top.insert(name.into(), walk(&mut tree, name));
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
        case "$word" in
            -p|--profile) ((i+=1)); continue ;;
            -*) continue ;;
        esac
        route="${route:+$route }$word"
    done
    case "$route" in
"#,
    );
    for (path, entries) in registry() {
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
        case "$word" in
            -p|--profile) ((i+=1)); continue ;;
            -*) continue ;;
        esac
        route="${route:+$route }$word"
    done
    case "$route" in
"#,
    );
    for (path, entries) in registry() {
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
    for word in $tokens[2..-1]
        if test $skip = 1
            set skip 0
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
    set -l key ''
    if test (count $route) -gt 0
        set key (string join ' ' -- $route)
    end
    switch "$key"
"#,
    );
    for (path, entries) in registry() {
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

#[cfg(test)]
mod tests {
    use super::*;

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
