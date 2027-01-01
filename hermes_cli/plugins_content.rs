//! Profile-local, read-only skill and automation blueprint registrations.
use super::plugins_load_guard::LoadGuard;
use crate::cron::blueprint_plugins::build_plugin_blueprint;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

pub struct Plugin<'a> {
    pub id: &'a str,
    pub name: &'a str,
    pub portable: bool,
    pub guard: &'a LoadGuard,
}

#[derive(Default)]
pub struct Content {
    skills: BTreeMap<String, Value>,
    blueprints: BTreeMap<String, Value>,
    registrations: BTreeMap<(&'static str, String), u64>,
    sequence: u64,
}

pub struct Registration {
    pub kind: &'static str,
    pub key: String,
    pub plugin: String,
    generation: u64,
}

fn skill_description(text: &str) -> String {
    use super::input_sanitize::whitespace;
    const LIMIT: usize = 1024;
    let text = text.trim_matches(whitespace).trim_matches(['\'', '"']);
    if text.chars().nth(LIMIT).is_none() {
        return text.to_owned();
    }
    let head: String = text.chars().take(LIMIT - 2).collect();
    if let Some(end) = head.rfind(whitespace).filter(|&i| i > 0) {
        let summary = head[..end].trim_end_matches(|c| whitespace(c) || ".,;:-–—(/".contains(c));
        format!("{summary}...")
    } else {
        let mut summary = head;
        summary.pop();
        summary.push_str("...");
        summary
    }
}

fn slug(name: &str) -> String {
    let value: String = name
        .to_lowercase()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect();
    let id = value.trim_matches(['-', '_']);
    if id.is_empty() {
        "plugin".into()
    } else {
        id.into()
    }
}

impl Content {
    pub fn skills(&self) -> &BTreeMap<String, Value> {
        &self.skills
    }

    pub fn blueprints(&self) -> &BTreeMap<String, Value> {
        &self.blueprints
    }

    pub fn plugin_skill_owners(&self, qualified: &str) -> BTreeSet<String> {
        let mut owners = BTreeSet::new();
        if let Some(entry) = self.skills.get(qualified) {
            for key in ["plugin_key", "plugin_name"] {
                if let Some(name) = entry[key].as_str().filter(|s| !s.is_empty()) {
                    owners.insert(name.to_owned());
                }
            }
        }
        if owners.is_empty() {
            owners.insert(qualified.split(':').next().unwrap_or_default().into());
        }
        owners
    }

    fn record(&mut self, kind: &'static str, key: String, plugin: &str) -> Registration {
        self.sequence += 1;
        self.registrations
            .insert((kind, key.clone()), self.sequence);
        Registration {
            kind,
            key,
            plugin: plugin.into(),
            generation: self.sequence,
        }
    }

    pub fn unregister(&mut self, registration: Registration) -> bool {
        let id = (registration.kind, registration.key);
        if self.registrations.get(&id) != Some(&registration.generation) {
            return false;
        }
        self.registrations.remove(&id);
        if id.0 == "skill" {
            self.skills.remove(&id.1);
        } else {
            self.blueprints.remove(&id.1);
        }
        true
    }

    /// The caller supplies the approved manifest and parser for this local file.
    pub fn register_skill(
        &mut self,
        plugin: &Plugin<'_>,
        name: &str,
        path: &Path,
        description: &str,
        frontmatter: Option<Value>,
        parse: impl FnOnce(&str) -> Result<Value, String>,
    ) -> Result<Registration, String> {
        if plugin.guard.abandoned() || plugin.name.is_empty() || plugin.id.is_empty() {
            return Err("inactive plugin".into());
        }
        if name.is_empty()
            || !name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
        {
            return Err("invalid skill name".into());
        }
        if !path.is_file() {
            return Err("SKILL.md not found".into());
        }
        let frontmatter = match frontmatter {
            Some(data) => data,
            None => {
                let data = std::fs::read(path).map_err(|e| e.to_string())?;
                parse(String::from_utf8_lossy(&data).trim_start_matches('\u{feff}'))?
            }
        };
        if !frontmatter.is_object() {
            return Err("invalid skill frontmatter".into());
        }
        let description = if description
            .trim_matches(super::input_sanitize::whitespace)
            .is_empty()
        {
            skill_description(frontmatter["description"].as_str().unwrap_or_default())
        } else {
            description.to_owned()
        };
        let namespace = if plugin.portable {
            slug(plugin.name)
        } else {
            plugin.name.to_owned()
        };
        let qualified = format!("{namespace}:{name}");
        let path = path.to_str().ok_or("non-UTF-8 skill path")?;
        plugin.guard.register("register_skill", || {
            if self.skills.get(&qualified).is_some_and(|old| plugin.portable ||
                (old["portable"] == true && old["plugin_key"] != plugin.id)) {
                return Err(format!("Plugin skill '{qualified}' is already registered"));
            }
            self.skills.insert(qualified.clone(), json!({
                "path":path,"plugin":namespace,"plugin_key":plugin.id,"plugin_name":plugin.name,
                "portable":plugin.portable,"bare_name":name,"description":description,"frontmatter":frontmatter
            }));
            Ok(self.record("skill", qualified, plugin.id))
        }).ok_or("abandoned load")?
    }

    pub fn register_automation_blueprint(
        &mut self,
        plugin: &Plugin<'_>,
        key: &str,
        raw: &Value,
        validate_schedule: impl FnOnce(&str) -> Result<(), String>,
    ) -> Option<Registration> {
        if plugin.guard.abandoned() || plugin.id.is_empty() {
            return None;
        }
        let blueprint = build_plugin_blueprint(plugin.name, key, raw, validate_schedule).ok()?;
        let qualified = blueprint["key"].as_str()?.to_owned();
        plugin.guard.register("register_automation_blueprint", || {
            if self.blueprints.contains_key(&qualified) {
                return None;
            }
            self.blueprints.insert(qualified.clone(), blueprint);
            Some(self.record("automation_blueprint", qualified, plugin.id))
        })?
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        plugin_name,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Existing {
        portable,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Entry {
        plugin_key,
    }
    Existing {
        plugin_key,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skill_summary_clips_at_words_or_character_boundaries() {
        let mut registry = Content::default();
        let plugin = Plugin {
            id: "n",
            name: "example",
            portable: false,
            guard: &LoadGuard::default(),
        };
        for (input, expected) in [
            (
                format!("'見出し — {}", "長".repeat(1025)),
                "見出し...".into(),
            ),
            ("長".repeat(1025), format!("{}...", "長".repeat(1021))),
            ("\"説明\"".into(), "説明".into()),
        ] {
            registry
                .register_skill(
                    &plugin,
                    "doc",
                    Path::new(file!()),
                    "",
                    Some(json!({"description":input})),
                    |_| unreachable!(),
                )
                .unwrap();
            assert_eq!(registry.skills()["example:doc"]["description"], expected);
        }
    }

    #[test]
    fn owner_fallback_and_portable_namespace() {
        let registry = Content::default();
        assert!(registry.plugin_skill_owners("foo:x").contains("foo"));
        assert_eq!(slug("_Foo.bar-"), "foo-bar");
        assert_eq!(slug("..."), "plugin");
    }

    #[test]
    fn replaced_entry_survives_old_handle() {
        let mut registry = Content::default();
        let guard = LoadGuard::default();
        let mut plugin = Plugin {
            id: "n",
            name: "example",
            portable: false,
            guard: &guard,
        };
        let path = Path::new(file!());
        let mut add = |p: &Plugin<'_>| {
            registry.register_skill(p, "doc", path, "", Some(json!({})), |_| unreachable!())
        };
        let old = add(&plugin).unwrap();
        let latest = add(&plugin).unwrap();
        plugin.portable = true;
        assert!(add(&plugin).is_err());
        assert!(!registry.unregister(old));
        assert!(registry.unregister(latest));
    }
}
