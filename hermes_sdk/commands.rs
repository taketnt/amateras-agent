//! Plugin commands. Host callbacks are explicit, no browser, process or prompt starts on registration.
pub use super::invocation::CommandContext;
use super::{
    ids::{PluginId, SessionId},
    services::{Choice, Services},
};
use serde_json::{Map, Value};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    time::Duration,
};
pub struct RpcContext<'a> {
    pub session_id: SessionId,
    pub services: &'a Services<'a>,
}
pub struct Rpc {
    pub name: String,
    pub callback: fn(&RpcContext<'_>, &Map<String, Value>) -> Value,
}
pub struct AuxiliaryTask {
    pub name: String,
    pub display_name: String,
    pub description: String,
    pub defaults: Map<String, Value>,
    pub inherit_from: Option<String>,
}
#[derive(Default, PartialEq, Eq)]
pub enum Kind {
    #[default]
    Text,
    Integer,
    Float,
}
impl Kind {
    fn accepts(&self, v: &Value) -> bool {
        match self {
            Self::Text => v.is_string(),
            Self::Integer => v.is_i64() || v.is_u64(),
            Self::Float => v.is_f64(),
        }
    }
}
pub type CliValue = Value;
#[derive(Default)]
pub struct CliArgument {
    pub name: String,
    pub help: String,
    pub flag: bool,
    pub kind: Kind,
    pub choices: Vec<CliValue>,
    pub default: CliValue,
    pub optional: bool,
    pub repeat: bool,
    pub negatable: bool,
    pub aliases: Vec<String>,
    pub hidden: bool,
}
fn short(s: &str) -> bool {
    s.len() == 2 && s.starts_with('-') && s.as_bytes()[1].is_ascii_alphabetic()
}
fn identifier(s: &str) -> bool {
    s.chars().next().is_some_and(char::is_alphabetic)
        && s.chars().all(|c| c.is_alphanumeric() || c == '_')
}
fn reserved(s: &str) -> bool {
    matches!(
        s,
        "-h" | "-p" | "-c" | "-r" | "--help" | "--profile" | "--continue" | "--resume"
    )
}
impl CliArgument {
    pub fn is_option(&self) -> bool {
        self.name.starts_with("--") || short(&self.name)
    }
    pub fn dest(&self) -> String {
        let n = if short(&self.name) {
            &self.name[1..]
        } else {
            self.name.strip_prefix("--").unwrap_or(&self.name)
        };
        n.replace('-', "_")
    }
    pub fn validate(&self) -> Result<(), &'static str> {
        let key = self.dest();
        if !identifier(&key)
            || matches!(key.as_str(), "func" | "command" | "help")
            || reserved(&self.name)
        {
            return Err("invalid or reserved argument");
        }
        if !self.is_option()
            && (self.flag || self.repeat || self.hidden || !self.aliases.is_empty())
        {
            return Err("expected an option");
        }
        if self.negatable && !(self.flag && self.name.starts_with("--")) {
            return Err("expected a long flag");
        }
        if self.flag
            && (!self.choices.is_empty()
                || !self.default.is_null()
                || self.kind != Kind::Text
                || self.repeat)
        {
            return Err("flags cannot take values or repeat");
        }
        if self.optional && self.is_option() {
            return Err("optional is positional only");
        }
        let mut names = BTreeSet::from([self.name.as_str()]);
        for alias in &self.aliases {
            if reserved(alias)
                || !names.insert(alias.as_str())
                || !(short(alias)
                    || alias
                        .strip_prefix("--")
                        .is_some_and(|s| identifier(&s.replace('-', "_"))))
            {
                return Err("invalid or duplicate alias");
            }
        }
        if self.choices.iter().any(|v| !self.kind.accepts(v)) {
            return Err("choice type mismatch");
        }
        if !self.default.is_null() {
            if self.default.is_array() != self.repeat {
                return Err("default shape mismatch");
            }
            let defaults = self
                .default
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or_else(|| std::slice::from_ref(&self.default));
            for v in defaults {
                if !self.kind.accepts(v) || (!self.choices.is_empty() && !self.choices.contains(v))
                {
                    return Err("invalid default");
                }
            }
        }
        Ok(())
    }
}
#[derive(Default)]
pub struct CliResult {
    pub text: String,
    pub status: u8,
}
#[derive(Clone, Copy)]
pub enum CliStyle {
    Info,
    Success,
    Warning,
    Error,
    Header,
}
pub trait CliUI {
    fn interactive(&self) -> bool;
    fn pick(
        &self,
        title: &str,
        labels: &[String],
        selected: &[usize],
        multiple: bool,
        description: &str,
        searchable: bool,
    ) -> Option<Vec<usize>>;
    fn ask(&self, prompt: &str, default: &str) -> Option<String>;
    fn confirm(&self, prompt: &str, default: bool) -> bool;
    fn prompt_model(
        &self,
        models: &[String],
        current: &str,
        title: &str,
        provider: Option<&str>,
    ) -> Option<String>;
    fn input(&self, _raw: bool, _max_bytes: usize) -> Option<String> {
        None
    }
    fn read_input(&self, raw: bool, max_bytes: usize) -> Result<String, &'static str> {
        if max_bytes == 0 {
            return Err("positive limit required");
        }
        self.input(raw, max_bytes)
            .filter(|s| s.len() <= max_bytes)
            .ok_or("input unavailable or too large")
    }
    fn choose(
        &self,
        title: &str,
        items: &[Choice],
        selected: &str,
        description: &str,
        searchable: bool,
    ) -> Option<String> {
        if items.is_empty() {
            return None;
        }
        let index = items.iter().position(|c| c.value == selected).unwrap_or(0);
        let answer = self.pick(
            title,
            &labels(items),
            &[index],
            false,
            description,
            searchable,
        )?;
        let [answer] = answer.as_slice() else {
            return None;
        };
        Some(items.get(*answer)?.value.clone())
    }
    fn checklist(&self, title: &str, items: &[Choice], selected: &[String]) -> Option<Vec<String>> {
        if items.is_empty() {
            return Some(vec![]);
        }
        let indices = items
            .iter()
            .enumerate()
            .filter_map(|(i, c)| selected.contains(&c.value).then_some(i))
            .collect::<Vec<_>>();
        self.pick(title, &labels(items), &indices, true, "", false)?
            .into_iter()
            .map(|i| items.get(i).map(|c| c.value.clone()))
            .collect()
    }
}
fn labels(items: &[Choice]) -> Vec<String> {
    items
        .iter()
        .map(|c| {
            if c.description.is_empty() {
                c.label.clone()
            } else {
                format!("{}  {}", c.label, c.description)
            }
        })
        .collect()
}
pub struct CliContext<'a> {
    pub plugin_id: PluginId,
    pub services: &'a Services<'a>,
    pub ui: Option<&'a dyn CliUI>,
    pub echo: &'a dyn Fn(&str, Option<CliStyle>),
    pub wait: &'a dyn Fn(Option<Duration>) -> bool,
}
impl CliContext<'_> {
    pub fn interactive(&self) -> bool {
        self.ui.is_some_and(|ui| ui.interactive())
    }
    pub fn echo(&self, text: &str, style: Option<CliStyle>) {
        (self.echo)(text, style);
    }
    pub fn wait(&self, seconds: Option<Duration>) -> bool {
        (self.wait)(seconds)
    }
}
pub enum ArgumentMode {
    Options,
    Text,
    Mixed,
}
pub struct SlashCommand {
    pub name: String,
    pub callback: fn(&CommandContext<'_>, &str) -> Option<String>,
    pub description: String,
    pub args_hint: String,
    pub argument_mode: Option<ArgumentMode>,
    pub dispatch_when_busy: bool,
}
pub struct CliCommand {
    pub name: String,
    pub callback: fn(&CliContext<'_>, &Map<String, CliValue>) -> Option<CliResult>,
    pub description: String,
    pub arguments: Vec<CliArgument>,
    pub aliases: Vec<String>,
}
impl CliCommand {
    pub fn validate(&self) -> Result<(), &'static str> {
        let mut options = BTreeSet::new();
        let mut destinations = BTreeSet::new();
        for arg in &self.arguments {
            arg.validate()?;
            if !destinations.insert(arg.dest()) {
                return Err("duplicate destination");
            }
            for name in std::iter::once(&arg.name).chain(&arg.aliases) {
                if !options.insert(name.clone()) {
                    return Err("duplicate argument");
                }
            }
            if arg.negatable && !options.insert(format!("--no-{}", &arg.name[2..])) {
                return Err("duplicate negation");
            }
        }
        Ok(())
    }
}
pub struct Skill {
    pub name: String,
    pub path: PathBuf,
    pub description: String,
}
pub struct LocaleDir {
    pub name: String,
    pub path: PathBuf,
}
fn resolve(root: &Path, path: &Path, dir: bool) -> Option<PathBuf> {
    let base = root.canonicalize().ok()?;
    let resolved = base.join(path).canonicalize().ok()?;
    (resolved.starts_with(&base)
        && if dir {
            resolved.is_dir()
        } else {
            resolved.is_file()
        })
    .then_some(resolved)
}
impl Skill {
    pub fn resolve(&self, root: &Path) -> Option<PathBuf> {
        resolve(root, &self.path, false)
    }
}
impl LocaleDir {
    pub fn resolve(&self, root: &Path) -> Option<PathBuf> {
        resolve(root, &self.path, true)
    }
}
pub struct IdleTask {
    pub name: String,
    pub callback: fn(&Services<'_>, &Value) -> Option<String>,
    pub interval_hours: f64,
    pub min_idle_hours: f64,
    pub immediate: bool,
}
pub enum Extension {
    Slash(SlashCommand),
    Cli(CliCommand),
    Skill(Skill),
    Auxiliary(AuxiliaryTask),
    Rpc(Rpc),
    Locale(LocaleDir),
    Idle(IdleTask),
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    AuxiliaryTask {
        name,
        display_name,
        description,
        defaults,
        inherit_from,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    Skill {
        name,
        path,
        description,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    LocaleDir {
        name,
        path,
    }
}

crate::native::patterns::compiled!(SHORT_OPTION_PATTERN, r#"\A(?:-[A-Za-z])\z"#);
