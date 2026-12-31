//! Match slash commands only. Never run a shell or read local paths during completion.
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
