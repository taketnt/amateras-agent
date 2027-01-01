//! Shared metadata, precedence and visibility rules for local skills.
//! Directories are provided by the host. No network, discovery scripts or
//! ambient application probes are involved.
use super::prompt_builder::{allowed, fingerprint, read_regular_text, safe_label};
use crate::hermes_cli::skills_config::{get_disabled_skills, Names};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::{Path, PathBuf},
};

const EXCLUDED: &[&str] = &["venv", "node_modules", "site-packages", "__pycache__"];
pub(crate) const SUPPORT: &[&str] = &["references", "scripts", "templates", "assets"];
const MAX_ENTRY: u64 = 1_048_576;
const MAX_SCAN: u64 = 32 * MAX_ENTRY;
const MAX_NAMES: usize = 50000;

pub fn valid_identifier(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 1024
        && !name.contains(['\\', ':', ','])
        && name
            .split('/')
            .all(|s| !s.is_empty() && !s.starts_with('.') && s == s.trim())
        && safe_label(name)
}
pub fn clip_skill_description(description: &str, limit: usize) -> String {
    let clean = description.split_whitespace().collect::<Vec<_>>().join(" ");
    if clean.chars().count() <= limit {
        return clean;
    }
    if limit <= 3 {
        return ".".repeat(limit);
    }
    let head = clean.chars().take(limit - 2).collect::<String>();
    let cut = if let Some((words, _)) = head.rsplit_once(' ') {
        words
            .trim_end_matches([' ', '.', ',', ';', ':', '-', '–', '—', '(', '/'])
            .to_string()
    } else {
        head.chars().take(limit - 3).collect()
    };
    format!("{cut}...")
}

fn scalar(text: &str) -> String {
    let text = text.trim();
    if text.starts_with('"') {
        if let Ok(s) = serde_json::from_str::<String>(text) {
            return s;
        }
    }
    if let Some(inner) = text.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')) {
        return inner.replace("''", "'");
    }
    text.split_once(" #")
        .map_or(text, |p| p.0)
        .trim()
        .to_string()
}
fn property(text: &str) -> Value {
    let text = text.trim();
    if let Some(inner) = text.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
        return json!(inner
            .split(',')
            .map(scalar)
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>());
    }
    if text.starts_with('{') {
        if let Ok(value) = serde_json::from_str(text) {
            return value;
        }
    }
    Value::String(scalar(text))
}

/// The local reader accepts a JSON mapping or plain YAML mappings with
/// scalar values, string lists and literal/folded description blocks.
/// Tags, imports, anchors and expressions are never evaluated.
fn mapping(text: &str) -> Option<Value> {
    if text.trim_start().starts_with('{') {
        return serde_json::from_str::<Value>(text)
            .ok()
            .filter(Value::is_object);
    }
    let lines: Vec<_> = text.lines().collect();
    let mut result = json!({});
    let mut stack: Vec<(usize, &str)> = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i].trim_end();
        i += 1;
        let stripped = line.trim_start();
        if stripped.is_empty() || stripped.starts_with('#') {
            continue;
        }
        let indent = line.len() - stripped.len();
        if line[..indent].contains('\t') {
            return None;
        }
        let item = stripped.strip_prefix("- ");
        while stack
            .last()
            .is_some_and(|(d, _)| *d > indent || (*d == indent && item.is_none()))
        {
            stack.pop();
        }
        if stack.len() > 12 {
            return None;
        }
        let mut slot = &mut result;
        for (_, key) in &stack {
            slot = slot.get_mut(*key)?
        }
        if let Some(value) = item {
            if slot.is_null() {
                *slot = json!([])
            }
            slot.as_array_mut()?.push(json!(scalar(value)));
            continue;
        }
        let (key, value) = stripped.split_once(':')?;
        let key = key.trim();
        if key.is_empty() || key.starts_with(['!', '&', '*']) || key == "<<" {
            return None;
        }
        if slot.is_null() {
            *slot = json!({})
        }
        let map = slot.as_object_mut()?;
        if map.contains_key(key) {
            return None;
        }
        let value = value.trim();
        let field = if value.is_empty() || value.starts_with('#') {
            stack.push((indent, key));
            Value::Null
        } else if matches!(value, ">" | ">-" | ">+" | "|" | "|-" | "|+") {
            let mut block = Vec::new();
            while let Some(row) = lines.get(i) {
                if !row.trim().is_empty() && row.len() - row.trim_start().len() <= indent {
                    break;
                }
                block.push(row.trim());
                i += 1;
            }
            Value::String(
                block
                    .join(if value.starts_with('>') { " " } else { "\n" })
                    .trim()
                    .into(),
            )
        } else {
            property(value)
        };
        map.insert(key.into(), field);
    }
    Some(result)
}

pub fn parse_frontmatter(raw: &str) -> Option<(Value, &str)> {
    let text = raw.trim_start_matches('\u{feff}');
    let mut lines = text.split_inclusive('\n');
    let first = lines.next().unwrap_or("");
    if first.trim_end() != "---" {
        return Some((json!({}), text));
    }
    let mut offset = first.len();
    for line in lines {
        if offset > 65536 {
            return None;
        }
        if line.trim_end() == "---" {
            return Some((
                mapping(&text[first.len()..offset])?,
                &text[offset + line.len()..],
            ));
        }
        offset += line.len();
    }
    None
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Tier {
    Project,
    Local,
    Create,
    External,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Unique,
    Ambiguous,
    Shadowed,
}
#[derive(Clone, Debug)]
pub struct Roots {
    pub local: PathBuf,
    pub create: Option<PathBuf>,
    pub external: Vec<PathBuf>,
    pub cwd: Option<PathBuf>,
    pub trusted_projects: BTreeSet<PathBuf>,
}
impl Roots {
    pub fn local(path: impl Into<PathBuf>) -> Self {
        Self {
            local: path.into(),
            create: None,
            external: Vec::new(),
            cwd: None,
            trusted_projects: BTreeSet::new(),
        }
    }
    pub fn search_roots(&self) -> io::Result<Vec<(Tier, PathBuf)>> {
        if !allowed() || super::safe_worker_policy::ignore_user_config() != Ok(false) {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let mut roots = Vec::new();
        if let Some(cwd) = self
            .cwd
            .as_deref()
            .filter(|p| p.is_absolute())
            .and_then(|p| p.canonicalize().ok())
        {
            if let Some(root) = cwd.ancestors().take(64).find(|p| p.join(".git").exists()) {
                if self
                    .trusted_projects
                    .iter()
                    .filter(|p| p.is_absolute())
                    .any(|p| p.canonicalize().as_deref().ok() == Some(root))
                {
                    for name in [".hermes/skills", ".agents/skills"] {
                        let path = root.join(name);
                        if path.canonicalize().as_deref().ok() == Some(&path) {
                            roots.push((Tier::Project, path))
                        }
                    }
                }
            }
        }
        roots.push((Tier::Local, self.local.clone()));
        roots.extend(self.create.iter().cloned().map(|p| (Tier::Create, p)));
        roots.extend(self.external.iter().cloned().map(|p| (Tier::External, p)));
        let mut seen = BTreeSet::new();
        let mut unique = Vec::new();
        for (tier, path) in roots {
            if !path.is_absolute() || path.is_symlink() {
                return Err(io::ErrorKind::PermissionDenied.into());
            }
            if !path.try_exists()? {
                continue;
            }
            let path = path.canonicalize()?;
            if !path.is_dir() || path.parent().is_none() {
                return Err(io::ErrorKind::InvalidInput.into());
            }
            if seen.insert(path.clone()) {
                unique.push((tier, path))
            }
        }
        Ok(unique)
    }
}

fn names(value: &Value) -> impl Iterator<Item = &str> {
    value
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_else(|| std::slice::from_ref(value))
        .iter()
        .filter_map(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}
#[derive(Clone, Debug)]
pub struct Availability {
    pub os: String,
    pub platform: Option<String>,
    pub apps: Names,
    pub environments: Names,
    pub tools: Option<Names>,
    pub toolsets: Option<Names>,
    pub disabled: Names,
    pub revoked: Names,
}
impl Default for Availability {
    fn default() -> Self {
        Self {
            os: std::env::consts::OS.into(),
            platform: None,
            apps: Names::new(),
            environments: Names::new(),
            tools: None,
            toolsets: None,
            disabled: Names::new(),
            revoked: Names::new(),
        }
    }
}
fn os_name(s: &str) -> String {
    match s.trim().to_lowercase().as_str() {
        "macos" => "darwin".into(),
        "windows" => "win32".into(),
        other => other.into(),
    }
}
impl Availability {
    pub fn from_config(config: &Value, platform: Option<&str>, essential: &Names) -> Self {
        Self {
            platform: platform.map(str::to_owned),
            disabled: get_disabled_skills(config, platform, essential),
            ..Default::default()
        }
    }
    pub fn supported(&self, meta: &Value) -> bool {
        let os = os_name(&self.os);
        let mut platforms = names(&meta["platforms"]).peekable();
        platforms.peek().is_none() || platforms.any(|s| os.starts_with(&os_name(s)))
    }
    pub fn offered(&self, meta: &Value) -> bool {
        let mut env = names(&meta["environments"]).peekable();
        if env.peek().is_some()
            && !env.any(|s| {
                let s = s.to_lowercase();
                !matches!(s.as_str(), "docker" | "s6" | "kanban") || self.environments.contains(&s)
            })
        {
            return false;
        }
        if !names(&meta["requires_apps"]).all(|s| self.apps.contains(s)) {
            return false;
        }
        let conditions = &meta["metadata"]["hermes"];
        if let Some(p) = self.platform.as_deref().filter(|s| !s.trim().is_empty()) {
            let mut wanted = names(&conditions["session_platforms"]).peekable();
            if wanted.peek().is_some() && !wanted.any(|s| s.eq_ignore_ascii_case(p.trim())) {
                return false;
            }
        }
        if self.tools.is_none() && self.toolsets.is_none() {
            return true;
        }
        for (suffix, have) in [("tools", &self.tools), ("toolsets", &self.toolsets)] {
            let has = |s: &str| have.as_ref().is_some_and(|set| set.contains(s));
            if names(&conditions[format!("fallback_for_{suffix}")]).any(has)
                || !names(&conditions[format!("requires_{suffix}")]).all(has)
            {
                return false;
            }
        }
        true
    }
}

#[derive(Clone, Debug)]
pub struct Skill {
    pub name: String,
    pub relative: String,
    pub category: String,
    pub description: String,
    pub tier: Tier,
    pub status: Status,
    pub load_name: Option<String>,
    pub disabled: bool,
    pub supported: bool,
    pub offered: bool,
    pub(crate) root: PathBuf,
    pub(crate) digest: [u8; 32],
}
impl Skill {
    pub fn visible(&self) -> bool {
        self.load_name.is_some() && !self.disabled && self.supported && self.offered
    }
    pub fn directory(&self) -> PathBuf {
        self.root.join(&self.relative)
    }
    fn aliases(&self) -> BTreeSet<&str> {
        [
            self.relative.as_str(),
            self.name.as_str(),
            self.relative.rsplit('/').next().unwrap_or_default(),
        ]
        .into_iter()
        .collect()
    }
}
#[derive(Debug, Default)]
pub struct Catalog {
    skills: Vec<Skill>,
    aliases: BTreeMap<String, Option<usize>>,
}
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum LookupError {
    Invalid,
    Missing,
    Ambiguous,
    Disabled,
    Unsupported,
    Changed,
    Refused,
}
impl Catalog {
    pub fn entries(&self) -> &[Skill] {
        &self.skills
    }
    pub fn visible(&self) -> impl Iterator<Item = &Skill> {
        self.skills.iter().filter(|e| e.visible())
    }
    pub fn resolve(&self, name: &str) -> Result<&Skill, LookupError> {
        let name = name.trim();
        if !valid_identifier(name) {
            return Err(LookupError::Invalid);
        }
        let idx = self
            .aliases
            .get(name)
            .ok_or(LookupError::Missing)?
            .ok_or(LookupError::Ambiguous)?;
        let entry = &self.skills[idx];
        if entry.status == Status::Shadowed {
            return Err(LookupError::Missing);
        }
        if entry.disabled {
            return Err(LookupError::Disabled);
        }
        if !entry.supported {
            return Err(LookupError::Unsupported);
        }
        Ok(entry)
    }
    pub fn scan(roots: &Roots, policy: &Availability) -> io::Result<Self> {
        let mut entries = Vec::new();
        let mut files_left = MAX_NAMES;
        let mut bytes = MAX_SCAN;
        for (tier, root) in roots.search_roots()? {
            let mut stack = vec![root.clone()];
            while let Some(dir) = stack.pop() {
                if dir.canonicalize()? != dir {
                    return Err(io::ErrorKind::PermissionDenied.into());
                }
                for child in fs::read_dir(&dir)? {
                    files_left = files_left
                        .checked_sub(1)
                        .ok_or_else(|| io::Error::other("skill inventory too large"))?;
                    let child = child?;
                    let kind = child.file_type()?;
                    let path = child.path();
                    let Some(name) = child.file_name().to_str().map(str::to_owned) else {
                        continue;
                    };
                    if name.starts_with('.') || EXCLUDED.contains(&name.as_str()) {
                        continue;
                    }
                    if kind.is_dir() {
                        if !SUPPORT.contains(&name.as_str()) && valid_identifier(&name) {
                            stack.push(path)
                        }
                        continue;
                    }
                    if !kind.is_file() || name != "SKILL.md" || dir == root {
                        continue;
                    }
                    let size = child.metadata()?.len();
                    if size > MAX_ENTRY {
                        continue;
                    }
                    if size > bytes {
                        return Err(io::Error::other("skill inventory too large"));
                    }
                    let mut limit = MAX_ENTRY.min(bytes);
                    let Ok(raw) = read_regular_text(&path, &mut limit) else {
                        continue;
                    };
                    bytes = bytes.saturating_sub(raw.len() as u64);
                    let Some((meta, _)) = parse_frontmatter(&raw) else {
                        continue;
                    };
                    let Some(rel) = dir.strip_prefix(&root).ok().and_then(Path::to_str) else {
                        continue;
                    };
                    let (category, folder) = rel.rsplit_once('/').unwrap_or(("", rel));
                    let name = meta["name"]
                        .as_str()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .unwrap_or(folder);
                    if !valid_identifier(name)
                        || name.contains('/')
                        || !valid_identifier(rel)
                        || policy.revoked.contains(name)
                        || policy.revoked.contains(rel)
                    {
                        continue;
                    }
                    let description = meta["description"]
                        .as_str()
                        .unwrap_or("")
                        .split_whitespace()
                        .collect::<Vec<_>>()
                        .join(" ");
                    let description = if super::prompt_builder::safe_description(&description) {
                        description
                    } else {
                        String::new()
                    };
                    entries.push(Skill {
                        name: name.to_owned(),
                        relative: rel.into(),
                        category: category.into(),
                        description,
                        tier,
                        root: root.clone(),
                        digest: fingerprint(&raw),
                        status: Status::Unique,
                        load_name: None,
                        disabled: false,
                        offered: policy.offered(&meta),
                        supported: policy.supported(&meta),
                    });
                }
            }
        }
        entries.sort_by(|a, b| (a.tier, &a.root, &a.relative).cmp(&(b.tier, &b.root, &b.relative)));
        Ok(Self::resolve_catalog(entries, &policy.disabled))
    }

    fn resolve_catalog(mut entries: Vec<Skill>, disabled: &Names) -> Self {
        let mut owners: BTreeMap<String, Vec<usize>> = BTreeMap::new();
        for (i, e) in entries.iter().enumerate() {
            for alias in e.aliases() {
                owners.entry(alias.into()).or_default().push(i)
            }
        }
        let mut aliases = BTreeMap::new();
        for (alias, indices) in owners {
            let best = indices[0];
            let first = &entries[best];
            let mut winners = indices
                .into_iter()
                .take_while(|&i| entries[i].tier == first.tier)
                .collect::<Vec<_>>();
            let winner = if winners.len() == 1 {
                Some(best)
            } else if winners
                .iter()
                .all(|&i| entries[i].root == first.root && entries[i].digest == first.digest)
            {
                let depth = |i: usize| entries[i].relative.matches('/').count();
                winners.sort_by_key(|&i| depth(i));
                (depth(winners[0]) < depth(winners[1])).then_some(winners[0])
            } else {
                None
            };
            aliases.insert(alias, (first.tier, winner));
        }
        for (i, e) in entries.iter_mut().enumerate() {
            let (tier, winner) = aliases[&e.name];
            if tier < e.tier || winner.is_some_and(|id| id != i) {
                e.status = Status::Shadowed
            } else if winner == Some(i) {
                e.load_name = Some(e.name.clone())
            } else {
                e.status = Status::Ambiguous;
                if aliases[&e.relative].1 == Some(i) {
                    e.load_name = Some(e.relative.clone())
                }
            }
            e.disabled = disabled.contains(&e.name)
                || e.load_name.as_ref().is_some_and(|n| disabled.contains(n));
        }
        Self {
            skills: entries,
            aliases: aliases.into_iter().map(|(k, (_, v))| (k, v)).collect(),
        }
    }
}

pub(crate) fn read_skill_file(path: &Path) -> Result<String, LookupError> {
    if !allowed()
        || super::safe_worker_policy::ignore_user_config() != Ok(false)
        || path.canonicalize().as_deref().ok() != Some(path)
    {
        return Err(LookupError::Refused);
    }
    let mut limit = MAX_ENTRY;
    read_regular_text(path, &mut limit).map_err(|_| LookupError::Refused)
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[
        Input::new("AMATERAS_KANBAN_BOARD", InputType::Text, None),
        Input::new("AMATERAS_KANBAN_TASK", InputType::Text, None),
        Input::new("AMATERAS_PLATFORM", InputType::Text, None),
    ]
};

crate::hermes_cli::config::readers! {
    SkillsCfg {
        disabled,
        external_dirs,
    }
}

pub fn lookup_platform_map(key: &str) -> Option<&'static str> {
    match key {
        "macos" => Some("darwin"),
        "linux" => Some("linux"),
        "windows" => Some("win32"),
        _ => None,
    }
}

pub const ORDERED_CONDITION_KEYS: &[&str] = &[
    "fallback_for_toolsets",
    "requires_toolsets",
    "fallback_for_tools",
    "requires_tools",
    "session_platforms",
];

crate::native::patterns::compiled!(LAST_WHITESPACE_PATTERN, r#"\s\S*\z"#);

crate::native::patterns::compiled!(CLIP_TRAIL_PATTERN, r#"[\s.,;:\-\x{2013}\x{2014}(/]+$"#);

crate::native::patterns::compiled!(NAMESPACE_PATTERN, r#"^[a-zA-Z0-9_-]+$"#);

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        load_name,
    }
    Item {
        default_field ["default"],
        description => "",
        prompt,
    }
}

pub const PROJECT_ROOT_MAX_DEPTH: usize = 64;
pub const SKILL_PROMPT_DESC_LIMIT: usize = 60;
pub const SKILL_PROMPT_DESC_LIMIT_MAX: usize = 1024;

crate::native::inputs::required! {
    Entry {
        name,
    }
    Item {
        default_field ["default"],
    }
    Var {
        key,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Files {
        skill_md ["SKILL.md"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Frontmatter {
        description => "",
        environments,
        metadata,
        name,
        platforms,
        requires_apps,
    }
    Item {
        key => "",
    }
    SkillsCfg {
        disabled,
        external_dirs,
    }
    Var {
        default_field ["default"] => "",
    }
}

crate::native::inputs::assign! {
    Entry {
        set_default ["default"],
        set_prompt ["prompt"],
    }
    Var {
        set_skill ["skill"],
    }
}

crate::native::inputs::checks! {
    Item {
        default_is_not_null ["default"] ne => null,
    }
}

crate::native::inputs::normalized! {
    Item {
        description_strip ["description"] trim true false => "",
        key_strip ["key"] trim true false => "",
    }
}
