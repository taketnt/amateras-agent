//! Runtime mutation checks over scope-qualified bindings from a non-executing parser.
use super::plugin_validate_private_imports::Api;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug)]
pub enum Operation {
    Import {
        local: String,
        module: String,
        name: String,
    },
    Alias {
        local: String,
        source: String,
    },
    Derived {
        local: String,
        owner: String,
    },
    AttributeWrite {
        owner: String,
        attribute: String,
    },
    Mutate {
        owner: String,
    },
    UnknownWrite,
}

#[derive(Clone, Debug)]
pub struct Site {
    pub file: String,
    pub line: usize,
    pub runtime: bool,
    pub operation: Operation,
}

fn bound(path: &str, tainted: &BTreeSet<String>) -> bool {
    tainted.contains(path)
        || path
            .match_indices('.')
            .any(|(i, _)| tainted.contains(&path[..i]))
}

/// Bindings must be qualified by lexical scope. Conservative union across branches.
pub fn core_override_findings(api: &Api, sites: &[Site]) -> Vec<String> {
    let mut tainted = BTreeSet::new();
    let mut edges: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for s in sites.iter().filter(|s| s.runtime) {
        match &s.operation {
            Operation::Import {
                local,
                module,
                name,
            } if api.is_core(module, name) => {
                tainted.insert(local.clone());
            }
            Operation::Alias { local, source }
            | Operation::Derived {
                local,
                owner: source,
            } => {
                for prefix in source
                    .match_indices('.')
                    .map(|(i, _)| &source[..i])
                    .chain(std::iter::once(source.as_str()))
                {
                    edges.entry(prefix.into()).or_default().push(local.clone());
                }
            }
            _ => {}
        }
    }
    let mut work: Vec<_> = tainted.iter().cloned().collect();
    while let Some(k) = work.pop() {
        for n in edges.remove(&k).unwrap_or_default() {
            if tainted.insert(n.clone()) {
                work.push(n);
            }
        }
    }
    let mut hits = BTreeSet::new();
    for s in sites.iter().filter(|s| s.runtime) {
        let name = match &s.operation {
            Operation::AttributeWrite { owner, attribute } if bound(owner, &tainted) => {
                format!("{owner}.{attribute}")
            }
            Operation::Mutate { owner } if bound(owner, &tainted) => owner.clone(),
            Operation::UnknownWrite => "unresolved runtime mutation".into(),
            _ => continue,
        };
        hits.insert((s.file.clone(), s.line, name));
    }
    hits.into_iter()
        .map(|(file, line, name)| format!("{name} ({file}:{line})"))
        .collect()
}

pub fn matches_mutators(value: &str) -> bool {
    matches!(
        value,
        "append"
            | "extend"
            | "insert"
            | "remove"
            | "pop"
            | "clear"
            | "update"
            | "setdefault"
            | "add"
            | "discard"
            | "popitem"
    )
}

pub fn matches_container_ctors(value: &str) -> bool {
    matches!(value, "set" | "dict" | "list" | "frozenset")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aliases_preserve_core_ownership() {
        let mut api = Api::default();
        api.packages.insert("agent".into());
        let ops = [
            Operation::Alias {
                local: "b".into(),
                source: "a.registry".into(),
            },
            Operation::Import {
                local: "a".into(),
                module: "agent".into(),
                name: "".into(),
            },
            Operation::Mutate { owner: "b".into() },
        ];
        let sites: Vec<_> = ops
            .into_iter()
            .enumerate()
            .map(|(i, operation)| Site {
                file: "plugin.py".into(),
                line: i + 1,
                runtime: true,
                operation,
            })
            .collect();
        assert_eq!(core_override_findings(&api, &sites), ["b (plugin.py:3)"]);
    }
}
