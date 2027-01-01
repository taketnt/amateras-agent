//! Browser migration on explicit profile-scoped inputs. Never starts a browser.
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

const KEYS: &[(&str, &str)] = &[
    ("AGENT_BROWSER_EXECUTABLE_PATH", "executable_path"),
    ("AGENT_BROWSER_PROFILE", "user_data_dir"),
    ("AGENT_BROWSER_ARGS", "chromium_args"),
    ("AGENT_BROWSER_HEADED", "headed"),
    ("AGENT_BROWSER_ENGINE", "engine"),
];

#[derive(Default)]
pub struct BrowserInputs {
    pub env: BTreeMap<String, String>,
    pub cwd: PathBuf,
    pub home: PathBuf,
    pub package_stores: Vec<PathBuf>,
    pub preserve: BTreeSet<String>,
}

#[derive(Default, Debug, PartialEq)]
pub struct Changes {
    pub moved: Vec<String>,
    pub removed: Vec<String>,
    pub pinned_profile: bool,
    pub was_disabled: bool,
}

pub fn agent_browser_env(
    dotenv: &BTreeMap<String, String>,
    launch_env: Option<&BTreeMap<String, String>>,
) -> BTreeMap<String, String> {
    KEYS.iter()
        .filter_map(|&(name, _)| {
            let value = dotenv
                .get(name)
                .filter(|s| !s.is_empty())
                .or_else(|| launch_env.and_then(|e| e.get(name)))?
                .trim();
            (!value.is_empty()).then(|| (name.to_owned(), value.to_owned()))
        })
        .collect()
}

fn decided(key: &str, value: &Value) -> bool {
    let word = value
        .as_str()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    match key {
        "engine" => !matches!(word.as_str(), "" | "auto"),
        "headed" => value == true || value == 1 || matches!(word.as_str(), "true" | "1" | "yes"),
        _ => !value.is_null() && value != "" && !value.as_array().is_some_and(Vec::is_empty),
    }
}

fn absolute(input: &BrowserInputs, value: &str) -> Option<PathBuf> {
    let path = Path::new(value);
    let path = if let Ok(rest) = path.strip_prefix("~") {
        input.home.join(rest)
    } else {
        input.cwd.join(path)
    };
    path.is_absolute().then_some(path)
}

fn convert(input: &BrowserInputs, key: &str, value: &str) -> Option<Value> {
    let word = value.to_ascii_lowercase();
    match key {
        "chromium_args" => {
            let args: Vec<_> = value
                .split([',', '\n'])
                .map(str::trim)
                .filter(|a| !a.is_empty())
                .collect();
            (!args.is_empty()).then(|| json!(args))
        }
        "headed" => {
            matches!(word.as_str(), "yes" | "1" | "on" | "true").then_some(Value::Bool(true))
        }
        "engine" => matches!(word.as_str(), "auto" | "chrome" | "lightpanda").then(|| json!(word)),
        "executable_path" => {
            let path = absolute(input, value)?.canonicalize().ok()?;
            for root in &input.package_stores {
                if path.starts_with(root.canonicalize().ok()?) {
                    return None;
                }
            }
            path.is_file().then(|| json!(value))
        }
        "user_data_dir" => {
            let path = absolute(input, value)?;
            Some(json!(path.to_str()?))
        }
        _ => None,
    }
}

pub fn move_agent_browser_env(browser: &mut Value, inputs: &BrowserInputs) -> Changes {
    let mut changes = Changes::default();
    if !browser.is_object() {
        return changes;
    }
    for &(name, key) in KEYS {
        if inputs.preserve.contains(key) || decided(key, &browser[key]) {
            continue;
        }
        let Some(raw) = inputs
            .env
            .get(name)
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        if let Some(value) = convert(inputs, key, raw) {
            changes.pinned_profile |= key == "user_data_dir" && value != raw;
            browser[key] = value;
            changes.moved.push(format!("{name} → browser.{key}"));
        }
    }
    changes
}

pub fn agent_browser_env_pending(config: &Value, inputs: &BrowserInputs) -> bool {
    let mut browser = config.get("browser").cloned().unwrap_or_else(|| json!({}));
    !move_agent_browser_env(&mut browser, inputs)
        .moved
        .is_empty()
}

pub fn migrate_to_52(config: &mut Value, inputs: &BrowserInputs) -> Result<Changes, &'static str> {
    if !config.is_object() {
        return Err("invalid configuration root");
    }
    let mut browser = config.get("browser").cloned().unwrap_or_else(|| json!({}));
    if browser.is_null() {
        browser = json!({});
    }
    let fields = browser.as_object_mut().ok_or("invalid browser section")?;
    let old = fields.remove("backend");
    let extension = fields.remove("extension_control");
    let mut changes = move_agent_browser_env(&mut browser, inputs);
    if let Some(value) = old {
        changes.was_disabled = value == false
            || value
                .as_str()
                .is_some_and(|s| s.trim().eq_ignore_ascii_case("off"));
        changes.removed.push("browser.backend".into());
    }
    if extension.is_some() {
        changes.removed.push("browser.extension_control".into());
    }
    if !changes.removed.is_empty() || !changes.moved.is_empty() {
        config["browser"] = browser;
    }
    Ok(changes)
}

crate::hermes_cli::config::readers! {
    Config {
        browser,
    }
}

crate::native::inputs::required! {
    Results {
        config_added,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Browser {
        backend ["backend"],
        extension_control ["extension_control"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Config {
        browser,
    }
}

crate::native::inputs::edits! {
    Browser {
        pop_backend remove ["backend"],
        pop_extension_control remove ["extension_control"],
    }
    Results {
        setdefault_notices insert ["notices"] => [],
    }
}

crate::native::inputs::assign! {
    Config {
        set_browser ["browser"],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn respects_explicit_choices() {
        let mut doc = json!({"browser":{"backend":"off","engine":"chrome"}});
        let mut input = BrowserInputs::default();
        input
            .env
            .insert("AGENT_BROWSER_ENGINE".into(), "lightpanda".into());
        input
            .env
            .insert("AGENT_BROWSER_ARGS".into(), "a,b\n c".into());
        let changes = migrate_to_52(&mut doc, &input).unwrap();
        assert!(changes.was_disabled);
        assert_eq!(doc["browser"]["engine"], "chrome");
        assert_eq!(doc["browser"]["chromium_args"], json!(["a", "b", "c"]));
        assert!(!agent_browser_env_pending(&doc, &input));
    }

    #[test]
    fn launch_values_are_opt_in() {
        let launch = BTreeMap::from([("AGENT_BROWSER_ENGINE".into(), "chrome".into())]);
        assert!(agent_browser_env(&BTreeMap::new(), None).is_empty());
        assert_eq!(agent_browser_env(&BTreeMap::new(), Some(&launch)), launch);
    }
}
