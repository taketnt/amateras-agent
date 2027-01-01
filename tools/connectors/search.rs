//! Merge host-supplied discovery rows. No calls to a hosted catalog.
use super::gateway::names::{format_connector_name, parse_connector_name, vendor_slug_candidates};
use serde_json::{json, Value};
use std::collections::BTreeMap;

pub fn connections_in_scope(defs: &[Value]) -> bool {
    defs.iter()
        .any(|d| d["function"]["name"] == "manage_connections")
}
#[derive(Default)]
pub struct ConnectorGroup {
    pub entries: Vec<Value>,
    pub degraded: Vec<String>,
}
fn trim(s: &str) -> &str {
    s.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}')
}
pub fn answers(group: &Value, query: &str) -> Option<bool> {
    if !group.is_object() {
        return Some(false);
    }
    if group["use_case"].is_null() {
        return None;
    }
    Some(
        group["use_case"]
            .as_str()
            .is_some_and(|s| trim(s) == trim(query)),
    )
}
fn entries(slugs: &[Value], schemas: &Value, visible: &dyn Fn(&str) -> bool) -> (Vec<Value>, bool) {
    let mut complete = true;
    let mut picked: BTreeMap<String, (usize, String, Value)> = BTreeMap::new();
    for (i, v) in slugs.iter().enumerate() {
        let Some(slug) = v.as_str() else {
            complete = false;
            continue;
        };
        let row = &schemas[slug];
        let Some(app) = row["connector"].as_str().filter(|s| !s.is_empty()) else {
            complete = false;
            continue;
        };
        let app = app.to_ascii_lowercase();
        let name = format_connector_name(&app, slug);
        let Some(parsed) = parse_connector_name(&name) else {
            complete = false;
            continue;
        };
        if parsed.connector != app || !visible(&name) {
            continue;
        }
        if format_connector_name(&app, row["tool"].as_str().unwrap_or(slug)) != name {
            complete = false;
            continue;
        }
        let mut index = i;
        if let Some((prior, was, _)) = picked.get(&name) {
            if was == slug || slug != vendor_slug_candidates(&app, parsed.tool)[0] {
                continue;
            }
            index = *prior;
        }
        let params = &row["input_schema"];
        if !params.is_object() {
            complete = false;
            continue;
        }
        let entry = json!({"type":"function","function":{"name":name,"description":row["description"].as_str().unwrap_or_default(),"parameters":params}});
        picked.insert(name, (index, slug.into(), entry));
    }
    let mut out = picked.into_values().collect::<Vec<_>>();
    out.sort_by_key(|t| t.0);
    (out.into_iter().map(|(_, _, row)| row).collect(), complete)
}
pub fn search_connectors(
    queries: &[String],
    defs: &[Value],
    hits: &Value,
    visible: &dyn Fn(&str) -> bool,
) -> Vec<ConnectorGroup> {
    let empty = || queries.iter().map(|_| ConnectorGroup::default()).collect();
    if !connections_in_scope(defs) || !visible("manage_connections") {
        return empty();
    }
    let Some(rows) = hits["results"].as_array() else {
        return empty();
    };
    let positional = rows.len() == queries.len()
        && rows
            .iter()
            .zip(queries)
            .all(|(r, q)| answers(r, q) != Some(false));
    let failures = hits["sources"]
        .as_object()
        .is_some_and(|m| m.values().any(|s| s["status"] != "ok"));
    queries
        .iter()
        .enumerate()
        .map(|(i, q)| {
            let bad = || ConnectorGroup {
                entries: vec![],
                degraded: vec!["connectors".into()],
            };
            let Some(row) = rows.get(i) else { return bad() };
            if !answers(row, q).unwrap_or(positional) {
                return bad();
            }
            let Some(slugs) = row["tools"].as_array() else {
                return bad();
            };
            let (entries, complete) = entries(slugs, &hits["schemas"], visible);
            let degraded = if failures || !complete || !row["error"].is_null() {
                vec!["connectors".into()]
            } else {
                vec![]
            };
            ConnectorGroup { entries, degraded }
        })
        .collect()
}
pub fn remote_schemas_for(
    names: &[String],
    defs: &[Value],
    response: &Value,
    visible: &dyn Fn(&str) -> bool,
) -> Value {
    let mut out = json!({});
    if !connections_in_scope(defs) || !visible("manage_connections") {
        return out;
    }
    for name in names {
        if parse_connector_name(name).is_none() || !visible(name) {
            continue;
        }
        let schema = &response["tools"][name.as_str()];
        if schema["parameters"].is_object() && schema["name"].as_str().is_none_or(|n| n == name) {
            out[name.as_str()] = json!({"description":schema["description"].as_str().unwrap_or_default(),"parameters":schema["parameters"]});
        }
    }
    out
}
#[test]
fn echoed_query_and_policy() {
    assert_eq!(
        answers(&json!({"use_case":"\u{feff} abc "}), "abc"),
        Some(true)
    );
    let defs = [json!({"function":{"name":"manage_connections"}})];
    let rows = search_connectors(
        &["one".into(), "two".into()],
        &defs,
        &json!({"results":[{"tools":[]},{"use_case":"one","tools":[]}]}),
        &|_| true,
    );
    assert!(rows
        .iter()
        .all(|r| r.entries.is_empty() && !r.degraded.is_empty()));
}

crate::native::inputs::fields! {
    @module result_inputs;
    Row {
        connected,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Schema {
        connector,
        description || "",
        file_downloadable,
        input_schema,
        source,
    }
}

crate::native::inputs::required! {
    Hits {
        results,
        schemas,
    }
    Row {
        connector,
    }
    Schema {
        connector,
    }
    Src {
        status,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Hits {
        known_connectors_or_knownconnectors ["known_connectors", "knownConnectors"],
    }
    Row {
        display_name_or_displayname ["display_name", "displayName"],
    }
    Schema {
        display_name_or_displayname ["display_name", "displayName"],
        search_hint_or_searchhint ["search_hint", "searchHint"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Group {
        error,
        tools,
        use_case,
    }
    Hits {
        connections || [],
        sources => {},
    }
}

crate::native::inputs::assign! {
    Field {
        set_names ["names"],
    }
}

crate::native::inputs::checks! {
    Schema {
        source_is_not_native ["source"] ne => "native",
    }
}
