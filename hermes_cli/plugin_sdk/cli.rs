//! CLI action registration and dispatch. The host owns terminal I/O.
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet};

pub const INTERRUPTED_STATUS: i32 = 130;
pub type CliOutcome = Option<(String, i32)>;

pub fn literal_help(text: &str) -> String {
    text.replace('%', "%%")
}

pub fn literal_description(text: &str) -> String {
    if text.contains("%(prog)") {
        literal_help(text)
    } else {
        text.to_owned()
    }
}

#[derive(Default, Debug)]
pub struct Action {
    pub path: Vec<String>,
    pub fields: Vec<Value>,
    pub terminal: bool,
}

#[derive(Debug)]
pub struct Command<'a> {
    pub action: &'a Action,
    pub arguments: BTreeMap<String, &'a Value>,
}

pub fn add_actions(actions: &[Action]) -> Result<BTreeMap<Vec<String>, Command<'_>>, String> {
    let mut commands = BTreeMap::new();
    let mut parents = BTreeSet::new();
    for action in actions {
        for depth in 0..action.path.len() {
            parents.insert(&action.path[..depth]);
        }
    }
    for action in actions {
        if commands.contains_key(&action.path) {
            return Err(format!("duplicate command {:?}", action.path));
        }
        let mut arguments = BTreeMap::new();
        for parent in actions.iter().filter(|a| action.path.starts_with(&a.path)) {
            for field in &parent.fields {
                let name = field["name"].as_str().ok_or("missing argument name")?;
                let dest = if name.starts_with('-') {
                    name.trim_start_matches('-').replace('-', "_")
                } else {
                    if parents.contains(parent.path.as_slice()) {
                        return Err("a command with subcommands takes only options".into());
                    }
                    name.to_owned()
                };
                if dest.is_empty() || arguments.insert(dest, field).is_some() {
                    return Err(format!("invalid or repeated argument {name}"));
                }
            }
        }
        commands.insert(action.path.clone(), Command { action, arguments });
    }
    Ok(commands)
}

pub fn parse_value(field: &Value, raw: &str) -> Result<Value, String> {
    let value = match field["kind"].as_str().unwrap_or("str") {
        "int" => Value::from(raw.parse::<i64>().map_err(|_| "expected integer")?),
        "float" => serde_json::Number::from_f64(raw.parse().map_err(|_| "expected number")?)
            .map(Value::Number)
            .ok_or("expected finite number")?,
        "str" => Value::String(raw.into()),
        _ => return Err("unsupported argument kind".into()),
    };
    if let Some(choices) = field["choices"].as_array() {
        if !choices.is_empty() && !choices.contains(&value) {
            return Err("invalid choice".into());
        }
    }
    Ok(value)
}

/// Only pass arguments declared by this action or its parents to the handler.
pub fn run_action(
    command: &Command<'_>,
    namespace: &Map<String, Value>,
    interrupted: bool,
    handler: impl FnOnce(Map<String, Value>, bool) -> CliOutcome,
) -> (String, i32) {
    if interrupted {
        return (String::new(), INTERRUPTED_STATUS);
    }
    let values = command
        .arguments
        .iter()
        .map(|(name, spec)| {
            let value = namespace.get(name).unwrap_or(&spec["default"]);
            (name.clone(), value.clone())
        })
        .collect();
    handler(values, command.action.terminal).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn inherited_options_cannot_be_shadowed() {
        let mut actions = [
            Action {
                fields: vec![json!({"name":"--scope-id"})],
                ..Action::default()
            },
            Action {
                path: vec!["show".into()],
                ..Action::default()
            },
        ];
        let commands = add_actions(&actions).unwrap();
        let result = run_action(
            &commands[&actions[1].path],
            &Map::new(),
            false,
            |args, term| {
                assert!(args.contains_key("scope_id") && !term);
                None
            },
        );
        assert_eq!(result.1, 0);
        actions[1].fields.push(json!({"name":"--scope_id"}));
        assert!(add_actions(&actions).is_err());
    }
}
