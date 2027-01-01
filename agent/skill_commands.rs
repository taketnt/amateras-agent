//! Session-owned slash commands. The table borrows one catalog snapshot;
//! reloading replaces names, descriptions and resolvers together.
use super::{
    prompt_cache_boundary::StablePrefixes,
    skill_utils::{Catalog, LookupError, Status},
};
use crate::{hermes_cli::commands::COMMAND_REGISTRY, tools::skills_tool::load};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

pub type Snapshot = BTreeMap<String, String>;
pub fn slugify_skill_name(name: &str) -> String {
    super::skill_bundles::slugify(name)
}

pub fn resolve_auto_load_skills(config: &Value) -> Vec<String> {
    let mut seen = BTreeSet::new();
    config["skills"]["auto_load"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty() && seen.insert(*s))
        .map(str::to_owned)
        .collect()
}

pub fn diff_command_snapshots(before: &Snapshot, after: &Snapshot) -> Value {
    let delta = |a: &Snapshot, b: &Snapshot| {
        a.iter()
            .filter(|(key, _)| !b.contains_key(*key))
            .map(|(name, desc)| json!({"name":name,"description":desc}))
            .collect::<Vec<_>>()
    };
    json!({"added":delta(after,before),"removed":delta(before,after),
        "unchanged":before.keys().filter(|s|after.contains_key(*s)).collect::<Vec<_>>(),"total":after.len()})
}

pub struct Commands<'a> {
    catalog: &'a Catalog,
    keys: BTreeMap<String, (&'a str, String)>,
}
#[derive(Default, Debug)]
pub struct Invocation {
    pub message: String,
    pub loaded: Vec<String>,
    pub missing: Vec<String>,
    pub disabled: Vec<String>,
    pub stable_prefix: Option<String>,
}
impl Invocation {
    fn with_instruction(mut self, rest: &str) -> Option<Self> {
        if self.loaded.is_empty() {
            return None;
        }
        if !rest.is_empty() {
            self.message.push_str("\n\nThe user has provided the following instruction alongside the skill invocation: ");
            self.stable_prefix = Some(self.message.clone());
            self.message.push_str(rest)
        }
        Some(self)
    }
    pub fn register_prefix(&self, prefixes: &StablePrefixes) {
        if let Some(prefix) = self
            .stable_prefix
            .as_deref()
            .filter(|p| self.message.starts_with(*p))
        {
            prefixes.register_stable_prefix(prefix)
        }
    }
}
impl<'a> Commands<'a> {
    pub fn scan(catalog: &'a Catalog, reserved: &BTreeSet<String>) -> Self {
        let mut blocked = COMMAND_REGISTRY
            .iter()
            .flat_map(|c| std::iter::once(c.name).chain(c.aliases.iter().copied()))
            .chain(reserved.iter().map(String::as_str))
            .map(slugify_skill_name)
            .collect::<BTreeSet<_>>();
        blocked.insert("skill".into());
        let mut keys = BTreeMap::new();
        for e in catalog.visible().filter(|e| e.status == Status::Unique) {
            let slug = slugify_skill_name(&e.name);
            if slug.is_empty() || blocked.contains(&slug) {
                continue;
            }
            let desc = if e.description.is_empty() {
                format!("Invoke the {} skill", e.name)
            } else {
                e.description.clone()
            };
            keys.entry(format!("/{slug}"))
                .or_insert((e.name.as_str(), desc));
        }
        Self { catalog, keys }
    }
    pub fn command_snapshot(&self) -> Snapshot {
        self.keys
            .iter()
            .map(|(key, (_, desc))| (key[1..].into(), desc.clone()))
            .collect()
    }
    pub fn resolve_slash_key(&self, command: &str) -> Option<&str> {
        let exact = format!("/{}", command.trim_start_matches('/').to_lowercase());
        self.keys
            .get_key_value(&exact)
            .or_else(|| self.keys.get_key_value(&exact.replace('_', "-")))
            .map(|(key, _)| key.as_str())
    }
    /// Unknown tokens, a duplicate, or a sixth key begin the user's text.
    pub fn split_stacked<'b>(&self, line: &'b str) -> (Vec<&str>, &'b str) {
        let mut keys = Vec::new();
        let mut rest = line.trim();
        while keys.len() < 5 && rest.starts_with('/') {
            let (token, tail) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
            let Some(key) = self.resolve_slash_key(token) else {
                break;
            };
            if keys.contains(&key) {
                break;
            }
            keys.push(key);
            rest = tail.trim_start();
        }
        (keys, rest)
    }
    pub fn invoke(&self, line: &str, session: Option<&str>) -> Option<Invocation> {
        let (keys, rest) = self.split_stacked(line);
        let names = keys.iter().map(|k| self.keys[*k].0);
        self.preload(names, session).with_instruction(rest)
    }
    pub fn preload<'b>(
        &self,
        names: impl IntoIterator<Item = &'b str>,
        session: Option<&str>,
    ) -> Invocation {
        let mut result = Invocation::default();
        let mut seen = BTreeSet::new();
        let mut blocks = vec![];
        let mut bytes = 0usize;
        for name in names.into_iter().map(str::trim).filter(|s| !s.is_empty()) {
            let key = match self.catalog.resolve(name) {
                Ok(skill) => skill.load_name.as_deref().unwrap_or(&skill.relative),
                Err(LookupError::Disabled) => {
                    result.disabled.push(name.to_owned());
                    continue;
                }
                Err(_) => {
                    result.missing.push(name.to_owned());
                    continue;
                }
            };
            if !seen.insert(key.to_owned()) {
                continue;
            }
            match load(self.catalog, key, session, true) {
                Ok(body) if bytes + body.len() <= 8 * 1024 * 1024 => {
                    bytes += body.len();
                    result.loaded.push(key.into());
                    blocks.push(format!("## {key}\n\n{body}"))
                }
                _ => result.missing.push(key.into()),
            }
        }
        if !blocks.is_empty() {
            result.message = format!(
                "Skills loaded: {}\n\n{}",
                result.loaded.join(", "),
                blocks.join("\n\n")
            );
        }
        result
    }
    pub fn invoke_bundle(
        &self,
        bundle: &Value,
        user: &str,
        session: Option<&str>,
    ) -> Option<(String, Vec<String>, Vec<String>)> {
        let disabled = self
            .catalog
            .entries()
            .iter()
            .filter(|e| e.disabled)
            .flat_map(|e| {
                e.load_name
                    .iter()
                    .cloned()
                    .chain(std::iter::once(e.relative.clone()))
            })
            .collect();
        super::skill_bundles::build_bundle_invocation_message(bundle, user, &disabled, |id| {
            let entry = self.catalog.resolve(id).ok()?;
            let key = entry.load_name.clone()?;
            let body = load(self.catalog, &key, session, true).ok()?;
            Some((key, body))
        })
    }
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new("AMATERAS_PLATFORM", InputType::Text, None)]
};

crate::hermes_cli::config::readers! {
    UserConfig {
        skills,
    }
}

pub fn matches_scan_skip_parts(value: &str) -> bool {
    matches!(value, ".git" | ".github" | ".hub" | ".archive" | ".locks")
}

crate::native::patterns::compiled!(SKILL_INVALID_CHARS_PATTERN, r#"[^\w-]"#);

crate::native::patterns::compiled!(SKILL_MULTI_HYPHEN_PATTERN, r#"-{2,}"#);

crate::native::patterns::compiled!(BUNDLE_LOADED_PATTERN, r#"(?m)^Skills loaded: (.+)$"#);

crate::native::inputs::fields! {
    Payload {
        load_names,
        revoked,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        description,
        name || "",
        tier,
    }
}

pub const MAX_WATCHED_SCOPES: usize = 32;
pub const MAX_STACKED_SKILLS: usize = 5;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Parsed {
        description,
    }
    SkillInfo {
        skill_identifier,
    }
    SkillsBlock {
        auto_load,
    }
}

crate::native::inputs::required! {
    Entry {
        path,
        status,
    }
    Info {
        name,
    }
    LoadedSkill {
        skill_dir,
    }
    Payload {
        error,
    }
    Row {
        name,
        revoked,
    }
    SkillInfo {
        skill_dir,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    LoadedSkill {
        raw_content_or_content ["raw_content", "content"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Frontmatter {
        description => "",
    }
    LoadedSkill {
        content || "",
        gateway_setup_hint,
        linked_files || {},
        name,
        path || "",
        raw_content,
        setup_needed,
        setup_note,
        setup_skipped,
        skill_dir,
        success,
    }
    UserConfig {
        skills,
    }
}

crate::native::inputs::assign! {
    Result {
        set_commands ["commands"],
    }
}

crate::native::inputs::checks! {
    LoadedSkill {
        has_setup_skipped ["setup_skipped"] truthy,
        has_skill_dir ["skill_dir"] truthy,
        has_success ["success"] truthy,
    }
}

crate::native::inputs::normalized! {
    Entry {
        name_strip ["name"] trim true true => "",
    }
}

/// Approved skill inputs for a single profile and project. Plugin directories
/// come from the enabled plugin inventory, never from slash command arguments.
pub struct SkillInputs {
    pub roots: super::skill_utils::Roots,
    pub availability: super::skill_utils::Availability,
    pub plugins: BTreeMap<String, std::path::PathBuf>,
    pub disabled_plugins: BTreeSet<String>,
    pub interactive: bool,
    pub reserved: BTreeSet<String>,
}
impl SkillInputs {
    pub fn local(roots: super::skill_utils::Roots) -> Self {
        Self {
            roots,
            availability: Default::default(),
            plugins: Default::default(),
            disabled_plugins: Default::default(),
            interactive: false,
            reserved: Default::default(),
        }
    }
}

struct Target {
    source: usize,
    identifier: String,
    display: String,
    description: String,
}

/// A complete scan is staged before publication. The command map and the
/// catalogs it addresses always belong to the same scan.
#[derive(Default)]
pub struct SkillIndex {
    sources: Vec<Catalog>,
    commands: BTreeMap<String, Target>,
}

impl SkillIndex {
    pub fn scan(input: &SkillInputs) -> std::io::Result<Self> {
        let filesystem = Catalog::scan(&input.roots, &input.availability)?;
        let mut commands = BTreeMap::new();
        for (key, (name, description)) in Commands::scan(&filesystem, &input.reserved).keys {
            let Some(identifier) = filesystem
                .resolve(name)
                .ok()
                .and_then(|s| s.load_name.clone())
            else {
                continue;
            };
            if key.len() > 129 {
                continue;
            }
            commands.insert(
                key,
                Target {
                    source: 0,
                    identifier,
                    display: name.into(),
                    description,
                },
            );
        }
        let mut sources = vec![filesystem];
        if input.interactive {
            let reserved: BTreeSet<_> = input
                .reserved
                .iter()
                .map(|s| s.trim_start_matches('/').to_lowercase())
                .collect();
            for (plugin, path) in &input.plugins {
                if input.disabled_plugins.contains(plugin) || !valid_part(plugin) {
                    continue;
                }
                let catalog =
                    Catalog::scan(&super::skill_utils::Roots::local(path), &input.availability)?;
                for skill in catalog
                    .visible()
                    .filter(|s| s.status == Status::Unique && valid_part(&s.name))
                {
                    let qualified = format!("{plugin}:{}", skill.name);
                    let lower = qualified.to_lowercase();
                    if lower.len() > 128
                        || reserved.contains(&lower)
                        || input.availability.disabled.contains(&qualified)
                        || input.availability.revoked.contains(&qualified)
                    {
                        continue;
                    }
                    let Some(identifier) = skill.load_name.clone() else {
                        continue;
                    };
                    let description = if skill.description.is_empty() {
                        format!("Invoke the {qualified} plugin skill")
                    } else {
                        skill.description.clone()
                    };
                    commands.entry(format!("/{lower}")).or_insert(Target {
                        source: sources.len(),
                        identifier,
                        display: qualified,
                        description,
                    });
                }
                sources.push(catalog);
            }
        }
        Ok(Self { sources, commands })
    }
    pub fn snapshot(&self) -> Snapshot {
        self.commands
            .iter()
            .map(|(key, t)| (key[1..].into(), t.description.clone()))
            .collect()
    }
    pub fn entries(&self) -> impl Iterator<Item = (&str, &str, bool)> {
        self.commands
            .iter()
            .map(|(key, t)| (&key[1..], t.description.as_str(), t.source != 0))
    }
    pub fn resolve(&self, word: &str) -> Option<&str> {
        let exact = format!("/{}", word.trim_start_matches('/').to_lowercase());
        self.commands
            .get_key_value(&exact)
            .or_else(|| self.commands.get_key_value(&exact.replace('_', "-")))
            .map(|(k, _)| k.as_str())
    }
    /// File content is read and vetted again at invocation. A changed file
    /// cannot run under the description published by an earlier scan.
    pub fn invoke(&self, line: &str, session: Option<&str>) -> Option<Invocation> {
        let mut rest = line.trim();
        let mut seen = BTreeSet::new();
        let mut result = Invocation::default();
        let mut blocks = vec![];
        let mut bytes = 0;
        while seen.len() < 5 && rest.starts_with('/') {
            let (token, tail) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
            let Some(key) = self.resolve(token) else {
                break;
            };
            if !seen.insert(key) {
                break;
            }
            let target = &self.commands[key];
            match load(
                &self.sources[target.source],
                &target.identifier,
                session,
                true,
            ) {
                Ok(body) if bytes + body.len() <= 8 * 1024 * 1024 => {
                    bytes += body.len();
                    result.loaded.push(target.display.clone());
                    blocks.push(format!("## {}\n\n{body}", target.display));
                }
                _ => result.missing.push(target.display.clone()),
            }
            rest = tail.trim_start();
        }
        if blocks.is_empty() {
            return None;
        }
        result.message = format!(
            "Skills loaded: {}\n\n{}",
            result.loaded.join(", "),
            blocks.join("\n\n")
        );
        result.with_instruction(rest)
    }
}
fn valid_part(name: &str) -> bool {
    super::skill_utils::valid_identifier(name)
        && !name.contains('/')
        && !name.chars().any(char::is_whitespace)
}
