//! Description-aware scoring for slash-menu completions, ported upstream from
//! superagent-ai/grok-cli `src/ui/slash-menu.ts`. Tiers: exact command token (0),
//! prefix (1), substring (2); description matches score 3 higher. Lower wins.

use serde_json::Value;

/// The lowercased value followed by its alphanumeric words.
pub fn tokenize_search_text(value: &str) -> Vec<String> {
    let normalized = value.to_lowercase();
    let words: Vec<String> = normalized
        .split(|c: char| !(c.is_ascii_lowercase() || c.is_ascii_digit()))
        .filter(|t| !t.is_empty())
        .map(str::to_owned)
        .collect();
    std::iter::once(normalized).chain(words).collect()
}

/// Trims, drops leading slashes and lowercases.
pub fn normalize_slash_search_query(query: &str) -> String {
    query.trim().trim_start_matches('/').to_lowercase()
}

fn score_fields(fields: &[String], query: &str, offset: u8) -> Option<u8> {
    let slashed = |f: &str| format!("/{f}");
    let tiers: [&dyn Fn(&str) -> bool; 3] = [
        &|f| f == query || slashed(f) == query,
        &|f| f.starts_with(query) || slashed(f).starts_with(query),
        &|f| f.contains(query),
    ];
    tiers
        .iter()
        .position(|matches| fields.iter().any(|f| matches(f)))
        .map(|tier| offset + tier as u8)
}

fn member(item: &Value, key: &str) -> String {
    match item.get(key) {
        Some(Value::String(s)) => s.clone(),
        None | Some(Value::Null) => String::new(),
        Some(other) => other.to_string(),
    }
}

/// `text` is the replacement token and `meta` the description. `None` is a miss.
pub fn score_slash_completion_item(item: &Value, query: &str) -> Option<u8> {
    let text = member(item, "text");
    let name = text.trim().trim_start_matches('/');
    let by_name = score_fields(&tokenize_search_text(name), query, 0);
    let by_meta = score_fields(&tokenize_search_text(&member(item, "meta")), query, 3);
    by_name.into_iter().chain(by_meta).min()
}

/// Adds matching `catalog` entries the prefix filter missed to `items` and sorts
/// by score, keeping order within a tier. Each result carries its score.
pub fn fuzzy_rank_slash_items(items: &[Value], catalog: &[Value], query: &str) -> Vec<(u8, Value)> {
    let token = |item: &Value| member(item, "text").trim().to_owned();
    let seen: std::collections::HashSet<String> = items.iter().map(token).collect();
    let mut ranked: Vec<(u8, Value)> = items
        .iter()
        .chain(catalog.iter().filter(|item| !seen.contains(&token(item))))
        .filter_map(|item| Some((score_slash_completion_item(item, query)?, item.clone())))
        .collect();
    ranked.sort_by_key(|(score, _)| *score);
    ranked
}
