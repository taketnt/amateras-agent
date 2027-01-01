//! Slash and workspace completion for an already authorized session.
use super::command_discovery::Catalog;
use serde_json::{json, Value};
pub fn slash(catalog: &Catalog, text: &str) -> Value {
    let Some(body) = text.strip_prefix('/') else {
        return json!({"items":[]});
    };
    if let Some((name, arg)) = body.split_once(' ') {
        let mut items = vec![];
        if let Some(cmd) = catalog.find(name) {
            for value in &cmd.sub {
                if value.to_lowercase().starts_with(&arg.to_lowercase()) {
                    items.push(json!({"text":value,"display":value,"meta":cmd.description}))
                }
            }
        }
        return json!({"items":items,"replace_from":name.chars().count()+2});
    }
    let needle = text.to_lowercase();
    let mut matches = Vec::new();
    for (spelling, canonical) in &catalog.canonical {
        if !spelling.starts_with(&needle) {
            continue;
        }
        let Some(entry) = catalog.find(canonical) else {
            continue;
        };
        let alias = spelling != &canonical.to_lowercase();
        if alias && canonical.to_lowercase().starts_with(&needle) {
            continue;
        }
        let usage = entry.skill.as_ref().map_or(0, |s| s.0);
        let score = (
            spelling != &needle,
            entry.skill.is_some(),
            std::cmp::Reverse(usage),
            spelling,
        );
        let value = if alias { spelling } else { canonical };
        matches.push((
            score,
            json!({"text":value,"display":value,"meta":entry.description}),
        ))
    }
    matches.sort_by(|a, b| a.0.cmp(&b.0));
    json!({"items":matches.into_iter().map(|(_,v)|v).collect::<Vec<_>>(),"replace_from":0})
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
