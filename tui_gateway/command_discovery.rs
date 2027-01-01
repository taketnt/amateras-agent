//! Profile-specific, read-only slash command catalog. The host opts in each command.
use crate::hermes_cli::commands::COMMAND_REGISTRY;
use serde_json::{json, Value};
use std::collections::BTreeMap;
#[derive(Default, Clone)]
pub struct Catalog {
    pub(super) entries: Vec<Entry>,
    pub(super) canonical: BTreeMap<String, String>,
}
#[derive(Clone)]
pub(super) struct Entry {
    pub name: String,
    pub description: String,
    pub category: String,
    pub sub: Vec<String>,
    pub skill: Option<(u64, String)>,
}
fn key(input: &str) -> String {
    format!("/{}", input.trim().trim_start_matches('/').to_lowercase())
}
fn valid(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && !name
            .chars()
            .any(|c| c == '/' || c.is_control() || c.is_whitespace())
}
impl Catalog {
    pub fn builtin(allowed: impl Fn(&str) -> bool) -> Self {
        let mut out = Self::default();
        for cmd in COMMAND_REGISTRY {
            if !allowed(cmd.name) || matches!(cmd.name, "sethome" | "set-home" | "approve" | "deny")
            {
                continue;
            }
            let mut desc = cmd.description.to_string();
            if !cmd.args_hint.is_empty() {
                desc.push(' ');
                desc.push_str(cmd.args_hint)
            }
            out.add(
                cmd.name,
                &desc,
                "Gateway",
                cmd.aliases,
                crate::hermes_cli::commands::subcommands(cmd.name),
            );
        }
        out
    }
    /// Terminal-only metadata stays opt-in even when all Gateway commands are visible.
    pub fn with_terminal_commands(mut self, allowed: impl Fn(&str) -> bool) -> Self {
        for (name, desc) in [
            ("cron", "Manage scheduled tasks"),
            ("tools", "Manage tools"),
            ("logs", "Show recent gateway log lines"),
            (
                "mouse",
                "Set mouse tracking preset [on|off|toggle|wheel|buttons|all]",
            ),
        ] {
            if allowed(name) {
                self.add(
                    name,
                    desc,
                    "TUI",
                    &[],
                    crate::hermes_cli::commands::subcommands(name),
                );
            }
        }
        self
    }
    pub fn add(
        &mut self,
        name: &str,
        description: &str,
        category: &str,
        aliases: &[&str],
        sub: &[&str],
    ) -> bool {
        if !valid(name)
            || self.canonical.contains_key(&key(name))
            || aliases.iter().chain(sub).any(|s| !valid(s))
        {
            return false;
        }
        let canonical = format!("/{name}");
        self.canonical.insert(key(name), canonical.clone());
        for alias in aliases {
            self.canonical
                .entry(key(alias))
                .or_insert_with(|| canonical.clone());
        }
        self.entries.push(Entry {
            name: canonical,
            description: description.into(),
            category: category.into(),
            sub: sub.iter().map(|s| s.to_string()).collect(),
            skill: None,
        });
        true
    }
    pub fn skill(&mut self, name: &str, desc: &str, usage: u64, origin: &str) -> bool {
        if !self.add(name, desc, "Skills", &[], &[]) {
            return false;
        }
        if let Some(entry) = self.entries.last_mut() {
            entry.skill = Some((usage, origin.into()))
        }
        true
    }
    pub(super) fn skill_snapshot(&self) -> crate::agent::skill_commands::Snapshot {
        self.entries
            .iter()
            .filter(|e| e.skill.is_some())
            .map(|e| (e.name[1..].to_lowercase(), e.description.clone()))
            .collect()
    }
    pub(super) fn without_skills(&self) -> Self {
        let mut base = self.clone();
        base.entries.retain(|e| e.skill.is_none());
        let names: std::collections::BTreeSet<_> = base.entries.iter().map(|e| &e.name).collect();
        base.canonical.retain(|_, name| names.contains(name));
        base
    }
    pub(super) fn find(&self, raw: &str) -> Option<&Entry> {
        let name = key(raw);
        let exact = self.canonical.get(&name);
        let canonical = exact.or_else(|| self.canonical.get(&name.replace('_', "-")))?;
        self.entries
            .iter()
            .find(|e| e.name == *canonical && (exact.is_some() || e.skill.is_some()))
    }
    pub fn resolve(&self, raw: &str) -> Option<Value> {
        let item = self.find(raw)?;
        Some(
            json!({"canonical":&item.name[1..],"description":item.description,"category":item.category}),
        )
    }
    pub fn describe(&self) -> Value {
        let mut groups: Vec<Value> = vec![];
        let mut pairs = vec![];
        let mut sub = json!({});
        let mut skills = json!({});
        let mut commands = json!({});
        for entry in &self.entries {
            let pair = json!([entry.name, entry.description]);
            pairs.push(pair.clone());
            if let Some(group) = groups.iter_mut().find(|g| g["name"] == entry.category) {
                if let Some(items) = group["pairs"].as_array_mut() {
                    items.push(pair)
                }
            } else {
                groups.push(json!({"name":entry.category,"pairs":[pair]}))
            }
            if !entry.sub.is_empty() {
                sub[&entry.name] = json!(entry.sub)
            }
            if let Some((usage, origin)) = &entry.skill {
                skills[&entry.name] = json!({"usage":usage,"origin":origin})
            }
        }
        for key in self.canonical.keys() {
            commands[key] = json!({"slash_exec":false})
        }
        json!({"pairs":pairs,"canon":self.canonical,"sub":sub,"categories":groups,"commands":commands,"skill_count":skills.as_object().map_or(0,|s|s.len()),"skills":skills})
    }
}

/// Match a whole label and its individual words. A name match always
/// outranks a description match, even when the description is exact.
pub(super) fn completion_rank(name: &str, description: &str, query: &str) -> Option<u8> {
    fn score(raw: &str, query: &str) -> Option<u8> {
        let lower = raw.to_lowercase();
        std::iter::once(lower.as_str())
            .chain(lower.split(|c: char| !c.is_ascii_alphanumeric()))
            .filter(|v| !v.is_empty())
            .filter_map(|s| {
                if s == query {
                    Some(0)
                } else if s.starts_with(query) {
                    Some(1)
                } else if s.contains(query) {
                    Some(2)
                } else {
                    None
                }
            })
            .min()
    }
    if query.is_empty() {
        return Some(0);
    }
    score(name.trim_start_matches('/'), query).or_else(|| score(description, query).map(|n| n + 3))
}
