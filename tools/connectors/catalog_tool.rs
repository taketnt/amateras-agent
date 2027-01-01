use super::{
    catalog::{Entry, Runner},
    operation::{ConnectionOperation, Target},
    targets::status_query_matches,
};
use serde_json::{json, Value};
pub const SEARCH_LIMIT: usize = 10;
pub const ACTIONS: &[&str] = &["search", "install"];
pub const ITEM_KINDS: &[&str] = &["plugin", "skill"];
pub fn check_args(args: &Value) -> Result<(), &'static str> {
    let object = args.as_object().ok_or("expected catalog request")?;
    if object
        .keys()
        .any(|k| !matches!(k.as_str(), "action" | "kind" | "query" | "items" | "reason"))
    {
        return Err("unknown catalog option");
    }
    if !args["kind"].is_null()
        && !args["kind"]
            .as_str()
            .is_some_and(|s| ITEM_KINDS.contains(&s))
    {
        return Err("unknown catalog kind");
    }
    match args["action"].as_str() {
        Some("search") => return Ok(()),
        Some("install") => (),
        _ => return Err("unknown catalog action"),
    }
    for item in args["items"]
        .as_array()
        .filter(|a| !a.is_empty())
        .ok_or("expected nonempty items")?
    {
        if item.as_object().is_none_or(|o| o.len() != 2)
            || !item["kind"]
                .as_str()
                .is_some_and(|s| ITEM_KINDS.contains(&s))
            || item["id"]
                .as_str()
                .is_none_or(|s| s.trim().is_empty() || s.chars().any(char::is_control))
        {
            return Err("expected only kind and id");
        }
    }
    Ok(())
}
pub fn search(entries: &[Entry], query: &str, kind: Option<&str>, profile: &str) -> Value {
    let mut rows = vec![];
    for &k in ITEM_KINDS {
        if kind.is_some_and(|s| s != k) || k == "skill" && query.trim().is_empty() {
            continue;
        }
        rows.extend(
            entries
                .iter()
                .filter(|e| {
                    e.kind == k
                        && !e.revoked
                        && status_query_matches(
                            Some(query.trim()),
                            &[&e.id, &e.title, &e.description],
                        )
                })
                .take(SEARCH_LIMIT)
                .map(Entry::row),
        );
    }
    json!({"results":rows,"installed_in":profile})
}
pub fn install(
    args: &Value,
    entries: &[Entry],
    id: &str,
    session: &str,
    profile: &str,
    call: &str,
    now: f64,
) -> Result<Runner, &'static str> {
    check_args(args)?;
    if args["action"] != "install" || profile.trim().is_empty() || session.trim().is_empty() {
        return Err("invalid installation context");
    }
    let mut targets = vec![];
    let mut seen = std::collections::BTreeSet::new();
    for item in args["items"].as_array().ok_or("missing items")? {
        let kind = item["kind"].as_str().ok_or("missing kind")?;
        let name = item["id"].as_str().ok_or("missing id")?.trim();
        if seen.insert((kind, name)) {
            targets.push(Target::new(name, kind, "install"));
        }
    }
    let mut op = ConnectionOperation::new(id, targets, session, profile, now)?;
    if !call.is_empty() {
        op.bind_call(call)?;
    }
    Runner::prepare(op, entries)
}
crate::native::inputs::fields! {
    Args {
        action,
        items,
        kind,
        query || "",
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Item {
        id || "",
        kind,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Rec {
        catalog,
    }
}

crate::native::inputs::required! {
    Args {
        action,
        items,
    }
    Cat {
        name,
    }
    Item {
        id,
        kind,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    The {
        install ["install"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cat {
        name,
    }
}

crate::native::inputs::normalized! {
    Item {
        id_strip ["id"] trim true true => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn no_untrusted_install_options() {
        assert!(check_args(
            &json!({"action":"install","items":[{"kind":"plugin","id":"id","repo":"x"}]})
        )
        .is_err());
        assert!(
            check_args(&json!({"action":"install","items":[{"kind":"skill","id":"s"}]})).is_ok()
        );
    }
}
