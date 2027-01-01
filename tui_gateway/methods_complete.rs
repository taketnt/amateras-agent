//! Slash and workspace completion for an already authorized session.
use super::command_discovery::Catalog;
use crate::hermes_cli::commands_completion::{
    normalize_skill_token, split_args, SlashCommandCompleter,
};
use serde_json::{json, Value};
use std::collections::BTreeSet;
const MENU_LIMIT: usize = 30;

pub fn slash(catalog: &Catalog, text: &str) -> Value {
    slash_with_tools(catalog, text, SlashCommandCompleter::default)
}
pub(super) fn slash_with_tools(
    catalog: &Catalog,
    text: &str,
    tools: impl FnOnce() -> SlashCommandCompleter,
) -> Value {
    if !text.starts_with('/')
        || text.len() > 8192
        || text
            .chars()
            .any(|c| c.is_control() || (c.is_whitespace() && c != ' '))
    {
        return json!({"items":[]});
    }
    let (done, word) = split_args(text);
    let Some(base) = done.first() else {
        return json!({"items":ranked(catalog,word,None),"replace_from":1});
    };
    let mut items = vec![];
    let offset = column(text);
    if let Some(entry) = catalog.find(base) {
        if entry.skill.is_some() {
            let mut used = BTreeSet::new();
            if word.starts_with('/')
                && done.len() < 5
                && done.iter().all(|token| {
                    token.starts_with('/')
                        && catalog.find(token).is_some_and(|item| item.skill.is_some())
                        && used.insert(normalize_skill_token(token))
                })
            {
                items = ranked(catalog, word, Some(&used));
            }
        } else if entry.name == "/tools" && done.len() > 1 {
            let arguments = text.split_once(' ').map_or("", |(_, args)| args);
            items = tools()
                .get_completions(&format!("/tools {arguments}"))
                .into_iter()
                .take(MENU_LIMIT)
                .map(|row| argument(&row.text, &row.detail))
                .collect();
        } else {
            if entry.name == "/verbose" {
                if let Some(v) = details(text) {
                    return v;
                }
            }
            if done.len() == 1 {
                let lower = word.to_lowercase();
                items = entry
                    .sub
                    .iter()
                    .filter(|v| {
                        v.to_lowercase().starts_with(&lower) && !v.eq_ignore_ascii_case(word)
                    })
                    .take(MENU_LIMIT)
                    .map(|v| argument(v, &entry.description))
                    .collect();
                if entry.name == "/verbose" {
                    for (name, meta) in [
                        ("details", "Control agent detail visibility"),
                        ("density", "Toggle compact display mode"),
                    ] {
                        if name.starts_with(&lower) && name != lower {
                            items.push(argument(name, meta))
                        }
                    }
                }
            }
        }
    }
    json!({"items":items,"replace_from":offset})
}

fn ranked(catalog: &Catalog, word: &str, used: Option<&BTreeSet<String>>) -> Vec<Value> {
    use super::command_discovery::completion_rank;
    let query = word.trim_start_matches('/').to_lowercase();
    let browse = word == "/";
    let mut commands = Vec::new();
    let mut skills = Vec::new();
    let mut by_name = std::collections::BTreeMap::new();
    for entry in &catalog.entries {
        let name = entry.name.trim_start_matches('/');
        let key = name.to_lowercase();
        if let Some((count, origin)) = &entry.skill {
            if (browse && *count == 0 && origin == "bundled")
                || used.is_some_and(|names| names.contains(&normalize_skill_token(name)))
            {
                continue;
            }
            if used.is_some()
                && !normalize_skill_token(name).starts_with(&normalize_skill_token(word))
            {
                continue;
            }
            let score = if used.is_some() {
                0
            } else if let Some(n) = completion_rank(name, &entry.description, &query) {
                n
            } else {
                continue;
            };
            skills.push(((score, std::cmp::Reverse(*count), key), entry));
        } else if used.is_none() {
            by_name.insert(entry.name.as_str(), entry);
            if let Some(score) = completion_rank(name, &entry.description, &query) {
                let fixed = browse
                    && entry.category == "Gateway"
                    && crate::hermes_cli::commands::COMMAND_REGISTRY
                        .iter()
                        .any(|cmd| cmd.name == name);
                commands.push((!fixed, score, name, entry));
            }
        }
    }
    if used.is_none() && !browse {
        for (alias, target) in &catalog.canonical {
            let name = &alias[1..];
            if !name.starts_with(&query) || target[1..].to_lowercase().starts_with(&query) {
                continue;
            }
            if let Some(entry) = by_name.get(target.as_str()) {
                commands.push((true, u8::from(name != query), name, *entry));
            }
        }
    }
    commands.sort_by_key(|(extra, score, _, _)| (*extra, *score));
    skills.sort_by(|a, b| a.0.cmp(&b.0));
    let mut items = vec![];
    let fixed = commands.iter().take_while(|row| !row.0).count();
    for (_, _, name, entry) in commands.into_iter().take(fixed + MENU_LIMIT) {
        let space = name == query && !matches!(name, "model" | "personality" | "skin");
        let token = if space {
            format!("{name} ")
        } else {
            name.to_owned()
        };
        items.push(json!({"text":token,"display":format!("/{name}"),"kind":"command","meta":entry.description}));
    }
    for (_, entry) in skills.into_iter().take(MENU_LIMIT) {
        let mut token = if used.is_some() {
            entry.name.clone()
        } else {
            entry.name[1..].to_owned()
        };
        if normalize_skill_token(&entry.name) == normalize_skill_token(word) {
            token.push(' ')
        }
        items.push(
            json!({"text":token,"display":entry.name,"kind":"skill","meta":entry.description}),
        );
    }
    items
}
fn argument(text: &str, meta: &str) -> Value {
    json!({"text":text,"display":text,"meta":meta,"kind":"command"})
}
fn details(text: &str) -> Option<Value> {
    let lower = text.to_lowercase();
    let suffix = lower.strip_prefix("/verbose details")?;
    let bare = suffix.is_empty();
    if !bare && !suffix.starts_with(' ') {
        return None;
    }
    let offset = if bare {
        text.chars().count()
    } else {
        column(text)
    };
    let mut items = Vec::new();
    let (done, word) = crate::hermes_cli::commands_completion::split_args(suffix);
    let sections = ["thinking", "tools", "subagents", "activity"];
    let modes = ["hidden", "collapsed", "expanded"];
    if done.is_empty() {
        for name in modes.into_iter().chain(["cycle"]).chain(sections) {
            if !name.starts_with(word) || name == word {
                continue;
            }
            let meta = if sections.contains(&name) {
                "section override"
            } else if name == "cycle" {
                "cycle global mode"
            } else {
                "global mode"
            };
            let lead = if bare { " " } else { "" };
            items.push(argument(&format!("{lead}{name}"), meta));
        }
    } else if done.len() == 1 && sections.contains(&done[0]) {
        for name in modes.into_iter().chain(["reset"]) {
            if !name.starts_with(word) || name == word {
                continue;
            }
            let meta = if name == "reset" {
                format!("clear {} override", done[0])
            } else {
                format!("set {}", done[0])
            };
            items.push(argument(name, &meta));
        }
    }
    Some(json!({"items":items,"replace_from":offset}))
}
fn column(text: &str) -> usize {
    text.rsplit_once(' ')
        .map_or(1, |(prefix, _)| prefix.chars().count() + 1)
}

use super::methods_complete_helpers::{entries, excluded, Entry, FileIndex};
use std::path::Path;

fn path_item(entry: &Entry, context: bool, dot: bool, fuzzy: bool, tag: &str) -> Value {
    let suffix = if entry.dir { "/" } else { "" };
    let rel = &entry.rel;
    let text = if context {
        let kind = if !tag.is_empty() {
            tag
        } else if entry.dir {
            "folder"
        } else {
            "file"
        };
        format!("@{kind}:{rel}{suffix}")
    } else {
        format!("{}{rel}{suffix}", if dot { "./" } else { "" })
    };
    let meta = if entry.dir {
        "dir"
    } else if fuzzy {
        rel.rsplit_once('/').map_or("", |(p, _)| p)
    } else {
        ""
    };
    json!({"text":text,"display":format!("{}{suffix}",entry.name()),"meta":meta})
}

pub(super) fn path_completion_items(root: &Path, word: &str, index: &mut FileIndex) -> Vec<Value> {
    if word.is_empty() || word.len() > 4096 || word.chars().any(char::is_control) {
        return vec![];
    }
    let context = word.starts_with('@');
    let query = word.strip_prefix('@').unwrap_or(word);
    if query.is_empty() {
        return [
            ("@diff", "git diff"),
            ("@staged", "staged diff"),
            ("@file:", "attach file"),
            ("@folder:", "attach folder"),
            ("@url:", "fetch url"),
            ("@git:", "git log"),
        ]
        .into_iter()
        .map(|(text, meta)| json!({"text":text,"display":text,"meta":meta}))
        .collect();
    }
    let (tag, part) = if context {
        match query.split_once(':') {
            Some((tag @ ("file" | "folder"), part)) => (tag, part),
            Some(_) => return vec![],
            None if matches!(query, "file" | "folder") => (query, ""),
            None => ("", query),
        }
    } else {
        ("", query)
    };
    let part = if context && !part.starts_with("//") {
        part.strip_prefix('/').unwrap_or(part)
    } else {
        part
    };
    if part.starts_with(['/', '~']) || part.contains('\\') || part.split('/').any(|s| s == "..") {
        return vec![];
    }
    let dot = part.starts_with("./");
    if context && tag != "folder" && !part.contains('/') && part.trim().chars().count() >= 2 {
        return index
            .search(root, part)
            .into_iter()
            .map(|e| path_item(e, true, false, true, tag))
            .collect();
    }
    let (dir, prefix) = part.rsplit_once('/').unwrap_or(("", part));
    let dir = dir
        .split('/')
        .filter(|v| !v.is_empty() && *v != ".")
        .collect::<Vec<_>>()
        .join("/");
    let prefix = if prefix == "." {
        String::new()
    } else {
        prefix.to_lowercase()
    };
    entries(root, &dir, false)
        .into_iter()
        .filter(|e| e.name().to_lowercase().starts_with(&prefix))
        .filter(|e| {
            !context || !(excluded(e.name()) || tag.is_empty() && e.name().starts_with('.'))
        })
        .filter(|e| tag.is_empty() || (tag == "folder") == e.dir)
        .take(30)
        .map(|e| path_item(&e, context, dot, false, tag))
        .collect()
}
