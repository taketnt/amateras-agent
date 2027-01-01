//! Catalogs are rebuilt from current, scoped definitions. Never enumerate hidden sources.
use super::registry::{Owner, Selection, ToolEntry, ToolRegistry};
use crate::approval::context::ApprovalContext;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::time::Instant;

pub struct Scope<'a> {
    pub registry: &'a ToolRegistry,
    pub selection: &'a Selection,
    pub ctx: &'a ApprovalContext,
    /// Operation-level visibility is supplied by the same policy owner that authorizes dispatch.
    pub visible: &'a dyn Fn(&ApprovalContext, &str) -> bool,
    pub preview: &'a dyn Fn(&str) -> Option<String>,
}
impl Scope<'_> {
    pub fn current(&self) -> bool {
        !self.ctx.session_key.is_empty()
            && self.selection.current(self.registry, self.ctx)
            && Instant::now() < self.selection.deadline
    }
    pub fn bridge_allowed(&self, name: &str) -> bool {
        self.current()
            && super::tool_labels::BRIDGE_TOOL_NAMES.contains(&name)
            && (self.visible)(self.ctx, name)
    }
    pub fn lookup(&self, name: &str) -> Option<(&ToolEntry, &Value)> {
        if !self.current() || !(self.visible)(self.ctx, name) {
            return None;
        }
        let schema = self.selection.definitions.get(name)?;
        let entry = self.registry.get_entry(name, &self.ctx.session_key)?;
        if schema["name"] != name || entry.name != name {
            return None;
        }
        Some((entry, schema))
    }
}
pub const CATALOG_SUMMARY_MAX_CHARS: usize = 80;
pub const CHARS_PER_TOKEN: usize = 4;
const STOP:&str="a an the my our your this that these those to of for in on at with from by and or me i it is are be please can how what which into about some via using use need want do does mcp tool tools";
const GROUPS: [&str; 11] = [
    "list show enumerate browse",
    "get fetch read retrieve view open info details",
    "find search query lookup",
    "create add new make insert generate compose",
    "update edit modify change patch rename",
    "delete remove trash",
    "send post deliver",
    "run execute exec invoke",
    "download pull export save",
    "upload push import attach",
    "publish host deploy share",
];
fn words(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for part in text
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|s| !s.is_empty())
    {
        let b = part.as_bytes();
        let mut start = 0;
        for i in 1..b.len() {
            if b[i].is_ascii_uppercase()
                && (!b[i - 1].is_ascii_uppercase()
                    || b.get(i + 1).is_some_and(u8::is_ascii_lowercase))
            {
                out.push(part[start..i].to_ascii_lowercase());
                start = i;
            }
        }
        out.push(part[start..].to_ascii_lowercase());
    }
    out
}
fn stem(w: &str) -> String {
    for suffix in ["ing", "ied", "ies", "ed", "s"] {
        if let Some(base) = w
            .strip_suffix(suffix)
            .filter(|s| s.len() >= 3 && !s.ends_with('s'))
        {
            if matches!(suffix, "ied" | "ies") {
                return format!("{base}y");
            }
            if matches!(suffix, "ing" | "ed")
                && [
                    "creat", "updat", "remov", "renam", "brows", "compos", "generat", "delet",
                    "invok", "execut", "retriev", "chang", "shar", "sav",
                ]
                .contains(&base)
            {
                return format!("{base}e");
            }
            return base.to_owned();
        }
    }
    w.into()
}
fn group(word: &str) -> Option<usize> {
    GROUPS.iter().position(|s| {
        s.split_whitespace()
            .any(|w| w == word || (word == "detail" && w == "details"))
    })
}
pub fn asks_to_publish(query: &str) -> bool {
    words(query).iter().any(|w| {
        matches!(
            stem(w).as_str(),
            "publish" | "host" | "share" | "upload" | "deploy"
        )
    })
}
pub fn first_sentence(description: &str) -> String {
    let mut out = String::new();
    for word in description.split_whitespace() {
        if !out.is_empty() {
            out.push(' ')
        }
        out.push_str(word);
        if word.ends_with(['.', '!', '?']) && !matches!(word, "etc." | "e.g." | "i.e.") {
            break;
        }
    }
    out
}
pub fn short_desc(description: &str) -> String {
    let text = first_sentence(description);
    if text.chars().count() <= CATALOG_SUMMARY_MAX_CHARS {
        return text;
    }
    let head = text
        .chars()
        .take(CATALOG_SUMMARY_MAX_CHARS)
        .collect::<String>();
    let clipped = head.rsplit_once(' ').map_or(head.as_str(), |(s, _)| s);
    format!("{}…", clipped.trim_end_matches([',', ';', ':', ' ']))
}
pub struct CatalogEntry {
    pub name: String,
    pub description: String,
    pub source: &'static str,
    pub source_name: String,
    fields: BTreeMap<String, u8>,
    actions: BTreeSet<usize>,
}
impl CatalogEntry {
    fn service(&self) -> &str {
        if matches!(self.source, "mcp" | "connectors") {
            self.source_name
                .strip_prefix("mcp-")
                .unwrap_or(&self.source_name)
        } else {
            ""
        }
    }
}
pub fn build_catalog(scope: &Scope<'_>) -> Vec<CatalogEntry> {
    let mut out = Vec::new();
    if !scope.current() {
        return out;
    }
    for name in scope.selection.definitions.keys() {
        if super::tool_labels::BRIDGE_TOOL_NAMES.contains(&name.as_str()) {
            continue;
        }
        let Some((entry, schema)) = scope.lookup(name) else {
            continue;
        };
        let description =
            (scope.preview)(schema["description"].as_str().unwrap_or_default()).unwrap_or_default();
        let (kind, source) = match &entry.owner {
            Owner::Mcp { server, .. } => ("mcp", format!("mcp-{server}")),
            _ if name.starts_with("connectors__") => (
                "connectors",
                name.split("__").nth(1).unwrap_or_default().to_owned(),
            ),
            _ if entry.toolset.starts_with("mcp-") => ("mcp", entry.toolset.clone()),
            _ => ("plugin", entry.toolset.clone()),
        };
        let mut fields = BTreeMap::new();
        let mut add = |text: &str, w: u8| {
            for token in words(text) {
                fields.insert(stem(&token), w);
            }
        };
        add(name.strip_prefix("mcp__").unwrap_or(name), 1);
        add(source.strip_prefix("mcp-").unwrap_or(&source), 1);
        add(&description, 1);
        if let Some(props) = schema["parameters"]["properties"].as_object() {
            for p in props.keys() {
                add(p, 1)
            }
        }
        add(&entry.search_hint, 2);
        add(name.rsplit("__").next().unwrap_or(name), 3);
        let actions = fields
            .iter()
            .filter_map(|(t, w)| if *w > 1 { group(t) } else { None })
            .collect();
        out.push(CatalogEntry {
            name: name.clone(),
            description,
            source: kind,
            source_name: source,
            fields,
            actions,
        });
    }
    if scope.current() {
        out
    } else {
        vec![]
    }
}
pub struct Match<'a> {
    pub entry: &'a CatalogEntry,
    pub strong: bool,
    pub missing: Vec<String>,
    pub coverage: f64,
    pub relevance: f64,
}
fn anchors(catalog: &[CatalogEntry], terms: &mut BTreeSet<String>) -> BTreeSet<String> {
    let mut aliases = BTreeSet::new();
    for entry in catalog {
        let service = entry.service();
        let parts = words(service)
            .into_iter()
            .filter(|w| !matches!(w.as_str(), "bot" | "official" | "server" | "api" | "mcp"))
            .collect::<Vec<_>>();
        let joined = parts.join("");
        if joined.is_empty() || group(&joined).is_some() {
            continue;
        }
        aliases.insert((parts, service));
        aliases.insert((vec![joined.clone()], service));
        if let Some(base) = joined.strip_suffix("bot").filter(|s| s.len() > 1) {
            aliases.insert((vec![base.into()], service));
        }
        for first in terms.iter().filter(|t| t.len() >= 3 && group(t).is_none()) {
            if let Some(tail) = joined
                .strip_prefix(first)
                .filter(|s| s.len() >= 3 && terms.contains(*s))
            {
                aliases.insert((vec![first.clone(), tail.into()], service));
            }
        }
    }
    let mut sorted = aliases.into_iter().collect::<Vec<_>>();
    sorted.sort_by_key(|(v, _)| std::cmp::Reverse(v.len()));
    let mut selected = BTreeSet::new();
    let mut used = BTreeSet::new();
    for (parts, name) in sorted {
        if parts.iter().all(|s| terms.contains(s))
            && (used.contains(&parts)
                || parts
                    .iter()
                    .all(|s| !used.iter().any(|v: &Vec<String>| v.contains(s))))
        {
            selected.insert(name.to_owned());
            used.insert(parts);
        }
    }
    for s in used.into_iter().flatten() {
        terms.remove(&s);
    }
    selected
}
pub fn resolve_search<'a>(
    catalog: &'a [CatalogEntry],
    query: &str,
    limit: usize,
) -> Vec<Match<'a>> {
    if limit == 0 || query.trim().is_empty() || query.len() > 4096 {
        return vec![];
    }
    let query = query.trim();
    let mut tokens = words(query).into_iter().collect::<BTreeSet<_>>();
    let services = anchors(catalog, &mut tokens);
    let anchored = !services.is_empty();
    let personal = tokens.contains("my") && tokens.iter().any(|w| group(&stem(w)) == Some(0));
    let entries = catalog
        .iter()
        .filter(|e| {
            services.is_empty()
                || services.contains(e.service())
                || e.name.eq_ignore_ascii_case(query)
        })
        .collect::<Vec<_>>();
    let mut counts = BTreeMap::new();
    for e in &entries {
        for k in e.fields.keys() {
            *counts.entry(k.as_str()).or_insert(0usize) += 1
        }
    }
    let mut terms = Vec::new();
    let mut seen = BTreeSet::new();
    for w in tokens {
        if STOP.split_whitespace().any(|s| w == s) {
            continue;
        }
        let root = stem(&w);
        let action = group(&root);
        let opts = action.map_or_else(
            || vec![root.clone()],
            |i| GROUPS[i].split_whitespace().map(stem).collect::<Vec<_>>(),
        );
        if !seen.insert(opts.clone()) {
            continue;
        }
        let count = opts
            .iter()
            .filter_map(|s| counts.get(s.as_str()))
            .max()
            .copied()
            .unwrap_or_default();
        let size = (entries.len() + 1) as f64;
        let weight = if count == 0 || entries.len() < 2 {
            1.
        } else {
            ((size / (count as f64 + 0.5)).ln() / (size / 1.5).ln()).max(0.25)
        };
        terms.push((w, root, action, opts, count > 0, weight));
    }
    let total = terms.iter().map(|t| t.5).sum::<f64>();
    let tails = entries
        .iter()
        .filter(|e| {
            e.name
                .rsplit("__")
                .next()
                .is_some_and(|tail| tail.eq_ignore_ascii_case(query))
        })
        .count();
    let mut hits = vec![];
    for e in entries {
        let exact = e.name.eq_ignore_ascii_case(query)
            || tails == 1
                && e.name
                    .rsplit("__")
                    .next()
                    .is_some_and(|s| s.eq_ignore_ascii_case(query));
        if exact {
            hits.push(Match {
                entry: e,
                strong: true,
                missing: vec![],
                coverage: 1.,
                relevance: f64::MAX,
            });
            continue;
        }
        if !anchored && terms.is_empty() {
            continue;
        }
        let (mut score, mut relevance, mut content, mut hints, mut absent_action) =
            (0., 0., false, 0, false);
        let mut missing = Vec::new();
        for (word, root, action, opts, _, weight) in &terms {
            let field = opts
                .iter()
                .filter_map(|s| e.fields.get(s))
                .max()
                .copied()
                .unwrap_or(0);
            if field == 0
                || field == 1
                    && !e.actions.is_empty()
                    && action.is_some_and(|i| !e.actions.contains(&i))
            {
                missing.push(word.clone());
                absent_action |= action.is_some();
                continue;
            }
            score += weight;
            content |= action.is_none();
            if e.fields.get(root) == Some(&2) {
                hints += 1
            }
            relevance +=
                *weight * field as f64 * if e.fields.contains_key(root) { 1. } else { 0.7 };
        }
        let coverage = if total == 0. { 1. } else { score / total };
        if !anchored && (coverage < 0.34 || !content && terms.iter().any(|t| t.2.is_none())) {
            continue;
        }
        let mut strong = (coverage >= 0.6 && terms.iter().all(|t| t.4)
            || hints >= 2 && missing.len() == 1 && content)
            && !absent_action;
        if !anchored && e.source == "mcp" {
            if personal
                && !["my", "mine", "own", "your"]
                    .iter()
                    .any(|s| e.fields.contains_key(*s))
            {
                missing.push("my".into())
            }
            strong &= missing.is_empty();
        }
        hits.push(Match {
            entry: e,
            strong,
            missing,
            coverage,
            relevance,
        });
    }
    hits.sort_by(|a, b| {
        b.strong
            .cmp(&a.strong)
            .then(b.coverage.total_cmp(&a.coverage))
            .then(b.relevance.total_cmp(&a.relevance))
            .then(a.entry.name.len().cmp(&b.entry.name.len()))
            .then(a.entry.name.cmp(&b.entry.name))
    });
    let strong = hits.iter().take_while(|h| h.strong).count();
    hits.truncate(limit.min(strong + 3));
    hits
}
pub fn search_catalog<'a>(
    catalog: &'a [CatalogEntry],
    query: &str,
    limit: usize,
) -> Vec<&'a CatalogEntry> {
    let hits = resolve_search(catalog, query, limit);
    let Some(first) = hits.first() else {
        return vec![];
    };
    if first.strong {
        return hits.iter().filter(|h| h.strong).map(|h| h.entry).collect();
    }
    let terms = words(query)
        .iter()
        .map(|w| stem(w))
        .collect::<BTreeSet<_>>();
    if terms.len() > 3
        || terms
            .iter()
            .any(|w| !catalog.iter().any(|e| e.fields.contains_key(w)))
    {
        return vec![];
    }
    hits.iter()
        .filter(|h| h.coverage == first.coverage)
        .map(|h| h.entry)
        .collect()
}
/// A direct match refers to a tool already present on the wire. Its
/// parameters should not be sent a second time as a discovery result.
pub struct Resolution<'a> {
    pub outcome: &'static str,
    pub hits: Vec<Match<'a>>,
    pub loaded: Vec<String>,
    pub unmatched: Vec<String>,
}
fn exact<'a>(catalog: &'a [CatalogEntry], query: &str) -> Option<&'a CatalogEntry> {
    let mut suffix = None;
    let mut ambiguous = false;
    for entry in catalog {
        if entry.name.eq_ignore_ascii_case(query) {
            return Some(entry);
        }
        if entry
            .name
            .rsplit("__")
            .next()
            .is_some_and(|s| s.eq_ignore_ascii_case(query))
        {
            ambiguous |= suffix.is_some();
            suffix = Some(entry);
        }
    }
    if ambiguous {
        None
    } else {
        suffix
    }
}
fn meaningful(query: &str) -> BTreeSet<String> {
    words(query)
        .into_iter()
        .filter(|w| !STOP.split_whitespace().any(|s| w == s))
        .collect()
}
fn states_purpose(entry: &CatalogEntry, terms: &BTreeSet<String>) -> bool {
    let first = words(&first_sentence(&entry.description))
        .into_iter()
        .map(|s| stem(&s))
        .collect::<BTreeSet<_>>();
    terms.iter().any(|t| {
        entry.fields.get(t).is_some_and(|n| *n > 1) || group(t).is_none() && first.contains(t)
    })
}
pub fn resolve_with_loaded<'a>(
    catalog: &'a [CatalogEntry],
    loaded: &[CatalogEntry],
    query: &str,
    limit: usize,
) -> Resolution<'a> {
    let mut result = Resolution {
        outcome: "none",
        hits: vec![],
        loaded: vec![],
        unmatched: vec![],
    };
    let query = query.trim();
    if limit == 0 || query.is_empty() || query.len() > 4096 {
        return result;
    }
    let precise = exact(catalog, query);
    if precise.is_none() {
        let direct = query.split_whitespace().collect::<Vec<_>>().join("_");
        if let Some(e) = exact(loaded, &direct) {
            result.outcome = "loaded";
            result.loaded.push(e.name.clone());
            return result;
        }
    }
    let mut terms = words(query).into_iter().collect();
    let services = anchors(catalog, &mut terms);
    let precise = precise.or_else(|| {
        if services.is_empty() {
            return None;
        }
        let tail = words(query)
            .into_iter()
            .filter(|w| terms.contains(w))
            .collect::<Vec<_>>()
            .join("_");
        let mut matches = catalog.iter().filter(|e| {
            services.contains(e.service())
                && e.name
                    .rsplit("__")
                    .next()
                    .is_some_and(|s| s.eq_ignore_ascii_case(&tail))
        });
        let first = matches.next()?;
        matches.next().is_none().then_some(first)
    });
    let mut hits = resolve_search(catalog, query, limit);
    if let Some(e) = precise {
        hits.retain(|h| h.entry.name != e.name);
        hits.insert(
            0,
            Match {
                entry: e,
                strong: true,
                missing: vec![],
                coverage: 1.,
                relevance: f64::MAX,
            },
        );
        hits.truncate(limit);
    }
    let terms = meaningful(query);
    if hits.iter().any(|h| h.strong) {
        result.outcome = "found";
    } else {
        if services.is_empty() {
            let stems = terms.iter().map(|w| stem(w)).collect::<BTreeSet<_>>();
            let tokens = words(query)
                .into_iter()
                .map(|w| stem(&w))
                .collect::<BTreeSet<_>>();
            result.loaded = resolve_search(loaded, query, loaded.len())
                .into_iter()
                .filter(|hit| {
                    let name = words(&hit.entry.name);
                    hit.strong && states_purpose(hit.entry, &stems)
                        || !name.is_empty() && name.iter().all(|w| tokens.contains(&stem(w)))
                })
                .take(2)
                .map(|m| m.entry.name.clone())
                .collect();
            if !result.loaded.is_empty() {
                result.outcome = "loaded";
                return result;
            }
        }
        if let Some(hit) = hits.first() {
            result.outcome = "partial";
            result.unmatched = hit.missing.clone()
        } else {
            result.unmatched = terms.into_iter().collect()
        }
    }
    result.hits = hits;
    result
}

pub fn source_summary(catalog: &[CatalogEntry]) -> Vec<Value> {
    let mut counts = BTreeMap::new();
    for entry in catalog {
        let source = entry
            .source_name
            .strip_prefix("mcp-")
            .unwrap_or(&entry.source_name);
        *counts.entry(source).or_insert(0usize) += 1;
    }
    counts
        .into_iter()
        .map(|(name, count)| serde_json::json!({"name":name,"tool_count":count}))
        .collect()
}

pub fn build_catalog_listing_with_form(
    catalog: &[CatalogEntry],
    max_tokens: usize,
) -> (Option<String>, &'static str) {
    let mut groups: BTreeMap<&str, Vec<&CatalogEntry>> = BTreeMap::new();
    for e in catalog {
        let label = e.source_name.strip_prefix("mcp-").unwrap_or(&e.source_name);
        groups
            .entry(if label.is_empty() { "other" } else { label })
            .or_default()
            .push(e)
    }
    if groups.is_empty() {
        return (None, "none");
    }
    for entries in groups.values_mut() {
        entries.sort_by(|a, b| a.name.cmp(&b.name))
    }
    let block = |label: &str, full: bool, summary: bool| {
        let entries = &groups[label];
        let n = entries.len();
        if summary {
            return format!("{label} ({n} tools — names not listed; discover via `tool_search`)");
        }
        let mut lines = vec![];
        if n > 1 {
            lines.push(format!("{label} tools ({n}):"))
        }
        if full || n == 1 {
            for e in entries {
                let desc = short_desc(&e.description);
                lines.push(if full && !desc.is_empty() {
                    format!("- {}: {desc}", e.name)
                } else {
                    format!("- {}", e.name)
                });
            }
        } else {
            lines.push(
                entries
                    .iter()
                    .map(|e| e.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", "),
            )
        }
        lines.join("\n")
    };
    let mut labels = groups.keys().copied().collect::<Vec<_>>();
    labels.sort_by_cached_key(|s| std::cmp::Reverse(block(s, false, false).chars().count()));
    let mut collapsed = BTreeSet::new();
    for n in 0..=labels.len() {
        if n > 0 {
            collapsed.insert(labels[n - 1]);
        }
        for full in [true, false] {
            let mut lines = vec![
                "Deferred tool catalog (call schemas via `tool_describe`, invoke via `tool_call`):"
                    .to_string(),
            ];
            for single in [true, false] {
                for (&label, entries) in &groups {
                    let summary = collapsed.contains(label);
                    if (entries.len() == 1 && !summary) == single {
                        lines.push(block(label, full, summary))
                    }
                }
            }
            let listing = lines.join("\n");
            if listing.chars().count().div_ceil(4) <= max_tokens {
                return (
                    Some(listing),
                    if n == labels.len() {
                        "groups"
                    } else if n > 0 {
                        "mixed"
                    } else if full {
                        "full"
                    } else {
                        "names"
                    },
                );
            }
        }
    }
    (None, "none")
}
#[test]
fn headings() {
    assert_eq!(
        first_sentence("Use e.g.  two tools. More."),
        "Use e.g. two tools."
    );
    assert_eq!(
        words("HTTPServerOAuth"),
        vec!["http", "server", "o", "auth"]
    );
    assert!(asks_to_publish("upload this"));
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    pub struct Service {
        name: String,
        display_name: String => "",
        connected: Option<bool> => null,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    pub struct Term {
        word: String,
        stem: String,
        alternatives: std::collections::BTreeSet<String>,
        weight: f64,
        known: bool,
    }
}

crate::native::patterns::compiled!(TOKEN_PATTERN, r#"[A-Za-z0-9]+"#);

crate::native::inputs::fields! {
    Params {
        properties,
    }
}

crate::native::inputs::required! {
    Row {
        name,
        tool_count,
        unavailable,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Words {
        my ["my"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Fn {
        parameters,
    }
    Td {
        function,
    }
}
