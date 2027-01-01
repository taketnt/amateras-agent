//! Project instructions for an explicitly bound local workspace.
use super::{
    context_file_sources::{Source, Status},
    runtime_cwd::RuntimeCwd,
};
use crate::{
    approval::threat_patterns::scan_for_threats, tools::builtin::files::guards::sensitive_path,
};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fs,
    io::Read,
    path::{Path, PathBuf},
};

#[derive(Default, Clone)]
pub struct ContextConfig {
    pub cwd: RuntimeCwd,
    pub profile: Option<PathBuf>,
    pub context_length: usize,
    pub context_file_max_chars: Option<usize>,
    pub allow_install_tree_fallback: bool,
    pub launch_artifact: bool,
    pub skip_context_files: bool,
    pub load_soul_identity: bool,
    pub skip_soul: bool,
    pub hosted: bool,
}
impl ContextConfig {
    pub fn max_chars(&self) -> usize {
        self.context_file_max_chars
            .filter(|n| *n > 0)
            .unwrap_or_else(|| {
                self.context_length
                    .saturating_mul(24)
                    .saturating_div(100)
                    .clamp(20_000, 500_000)
            })
    }
}
#[derive(Default, Clone)]
pub struct ContextFiles {
    pub project: String,
    pub identity: Option<String>,
    pub sources: Vec<Source>,
    pub warnings: Vec<String>,
}
impl ContextFiles {
    pub fn drain_truncation_warnings(&mut self) -> Vec<String> {
        std::mem::take(&mut self.warnings)
    }
}
pub(super) fn allowed() -> bool {
    super::safe_worker_policy::safe_worker_enabled() == Ok(false)
}
pub(super) fn fingerprint(text: &str) -> [u8; 32] {
    Sha256::digest(text.as_bytes()).into()
}

pub(super) fn safe_label(label: &str) -> bool {
    !label
        .chars()
        .any(|c| c.is_control() || matches!(c, '[' | ']' | '<' | '>'))
        && scan_for_threats(label, "context").is_ok_and(|hits| hits.is_empty())
}

const MAX_FILE: u64 = 2 * 1024 * 1024;
const MAX_INPUT: u64 = 8 * 1024 * 1024;
const MAX_RULES: usize = 256;

#[cfg(unix)]
pub(crate) fn read_regular_text(path: &Path, budget: &mut u64) -> Result<String, Status> {
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    let meta = fs::symlink_metadata(path).map_err(|_| Status::Unreadable)?;
    if !meta.is_file() || meta.nlink() != 1 || meta.len() > MAX_FILE.min(*budget) {
        return Err(Status::Skipped);
    }
    let matches = |other: &fs::Metadata| {
        other.is_file()
            && other.dev() == meta.dev()
            && other.ino() == meta.ino()
            && other.nlink() == 1
    };
    let mut options = fs::OpenOptions::new();
    // O_NOFOLLOW | O_NONBLOCK. Verify identity and the canonical path
    // again after opening, before reading a byte from the descriptor.
    #[cfg(target_os = "linux")]
    options.custom_flags(0o400000 | 0o4000);
    #[cfg(target_os = "macos")]
    options.custom_flags(0x100 | 0x4);
    let file = options
        .read(true)
        .open(path)
        .map_err(|_| Status::Unreadable)?;
    if !matches(&file.metadata().map_err(|_| Status::Unreadable)?)
        || path.canonicalize().as_deref().ok() != Some(path)
        || !fs::symlink_metadata(path).is_ok_and(|m| matches(&m))
    {
        return Err(Status::Skipped);
    }
    let limit = MAX_FILE.min(*budget);
    let mut bytes = Vec::new();
    file.take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| Status::Unreadable)?;
    *budget = budget.saturating_sub(bytes.len() as u64);
    if bytes.len() as u64 > limit || bytes.contains(&0) {
        return Err(Status::Skipped);
    }
    String::from_utf8(bytes).map_err(|_| Status::Unreadable)
}
fn read_regular(path: &Path, budget: &mut u64) -> Result<String, Status> {
    let raw = read_regular_text(path, budget)?;
    Ok(raw
        .trim_start_matches('\u{feff}')
        .trim()
        .replace("\r\n", "\n"))
}
#[cfg(not(unix))]
pub(crate) fn read_regular_text(_: &Path, _: &mut u64) -> Result<String, Status> {
    Err(Status::Skipped)
}

pub(super) fn read_project(path: &Path, budget: &mut u64) -> Result<String, Status> {
    // Only names selected by discovery are eligible. In particular a
    // symlink to a credential file inside the same checkout is refused.
    if sensitive_path(path) || path.canonicalize().as_deref().ok() != Some(path) {
        return Err(Status::Skipped);
    }
    read_regular(path, budget)
}

pub(super) fn scan_context_content(text: &str, label: &str, authored: bool) -> (String, Status) {
    let hits = scan_for_threats(text, "context").unwrap_or_else(|_| vec!["scan failed".into()]);
    if hits.is_empty() {
        (text.into(), Status::Loaded)
    } else if authored {
        (text.into(), Status::Flagged)
    } else {
        (
            format!(
                "[BLOCKED: {label} contained potential prompt injection ({}). Content not loaded.]",
                hits.join(", ")
            ),
            Status::Blocked,
        )
    }
}

fn strip_yaml_frontmatter(content: &str) -> &str {
    if let Some(rest) = content.strip_prefix("---") {
        if let Some((_, body)) = rest.split_once("\n---") {
            let body = body.trim_start_matches('\n');
            if !body.is_empty() {
                return body;
            }
        }
    }
    content
}

fn omitted_headings(text: &str, start: usize, end: usize) -> Vec<String> {
    let mut offset = 0;
    let mut fenced = false;
    let mut heads = vec![];
    for line in text.split_inclusive('\n') {
        if offset >= end {
            break;
        }
        let s = line.trim();
        if s.starts_with("```") || s.starts_with("~~~") {
            fenced = !fenced
        } else if !fenced && offset >= start {
            let title = s.trim_start_matches('#');
            if (1..=6).contains(&(s.len() - title.len()))
                && title
                    .strip_prefix(' ')
                    .and_then(|t| t.chars().next())
                    .is_some_and(|c| !c.is_whitespace())
            {
                if heads.len() == 15 {
                    heads.push("...".into());
                    break;
                }
                heads.push(title.trim().chars().take(160).collect())
            }
        }
        offset += line.chars().count();
    }
    heads
}

pub(super) fn truncate_content(
    text: String,
    label: &str,
    limit: usize,
    read_path: &str,
    warnings: Option<&mut Vec<String>>,
) -> String {
    let n = text.chars().count();
    if n <= limit {
        return text;
    }
    if let Some(w) = warnings {
        w.push(format!(
            "Context file {label} TRUNCATED: {n} chars exceeds limit of {limit}"
        ))
    }
    let head = limit * 7 / 10;
    let tail = limit / 5;
    let headings = omitted_headings(&text, head, n - tail);
    let omitted = if headings.is_empty() {
        String::new()
    } else {
        format!(" Omitted sections: {}.", headings.join("; "))
    };
    let prefix = text.chars().take(head).collect::<String>();
    let suffix = text.chars().skip(n - tail).collect::<String>();
    format!("{prefix}\n\n[...truncated {label}: kept {head}+{tail} of {n} chars. The middle is omitted.{omitted} If you need the full instructions, read the complete file with the read_file tool: {read_path}]\n\n{suffix}")
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Hermes,
    Agents,
    Claude,
    Cursor,
    Soul,
}

struct Builder {
    files: ContextFiles,
    cap: usize,
    budget: u64,
    suppressed: bool,
    winner: Option<Kind>,
    seen: HashSet<[u8; 32]>,
    sections: Vec<String>,
}
impl Builder {
    // Return whether this name wins within its own directory, even when
    // a different type has shadowed the entire group.
    fn candidate(&mut self, kind: Kind, path: PathBuf, label: String) -> bool {
        if fs::symlink_metadata(&path).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound) {
            return false;
        }
        let soul = kind == Kind::Soul;
        if !safe_label(&label) {
            self.files.sources.push(Source::new(
                "(invalid name)".into(),
                path.parent().unwrap_or(Path::new("")).to_owned(),
                "",
                Status::Skipped,
            ));
            return false;
        }
        let read = if soul {
            read_regular(&path, &mut self.budget)
        } else {
            read_project(&path, &mut self.budget)
        };
        let raw = match read {
            Ok(raw) => raw,
            Err(status) => {
                self.files
                    .sources
                    .push(Source::new(label, path, "", status));
                return false;
            }
        };
        let status = if raw.is_empty() {
            Status::Empty
        } else if !soul && self.suppressed {
            Status::Suppressed
        } else if !soul && *self.winner.get_or_insert(kind) != kind {
            Status::Shadowed
        } else if kind == Kind::Agents && !self.seen.insert(fingerprint(&raw)) {
            Status::Duplicate
        } else {
            let authored = soul
                && fs::symlink_metadata(path.with_file_name("distribution.yaml"))
                    .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound);
            let content = if kind == Kind::Hermes {
                strip_yaml_frontmatter(&raw)
            } else {
                &raw
            };
            let (body, mut status) = scan_context_content(content, &label, authored);
            let mut section = if soul {
                body
            } else {
                format!("## {label}\n\n{body}")
            };
            if section.chars().count() > self.cap && status == Status::Loaded {
                status = Status::Truncated
            }
            if kind != Kind::Cursor {
                section = truncate_content(
                    section,
                    &label,
                    self.cap,
                    &label,
                    Some(&mut self.files.warnings),
                );
            }
            if soul {
                self.files.identity = Some(section)
            } else {
                self.sections.push(section)
            }
            status
        };
        self.files
            .sources
            .push(Source::new(label, path, &raw, status));
        !raw.is_empty()
    }

    fn discover(&mut self, cwd: &Path) {
        let root = cwd
            .ancestors()
            .find(|p| p.join(".git").exists())
            .unwrap_or(cwd);
        let dirs: Vec<_> = cwd
            .ancestors()
            .take_while(|p| p.starts_with(root))
            .collect();
        'nearest: for dir in &dirs {
            for name in [".hermes.md", "HERMES.md"] {
                let path = dir.join(name);
                if path.is_file() {
                    self.candidate(Kind::Hermes, path, name.into());
                    break 'nearest;
                }
            }
        }
        for (depth, dir) in dirs.iter().enumerate().rev() {
            for name in ["AGENTS.override.md", "AGENTS.md", "agents.md"] {
                if self.candidate(
                    Kind::Agents,
                    dir.join(name),
                    format!("{}{name}", "../".repeat(depth)),
                ) {
                    break;
                }
            }
        }
        for name in ["CLAUDE.md", "claude.md"] {
            if self.candidate(Kind::Claude, cwd.join(name), name.into()) {
                break;
            }
        }
        self.candidate(
            Kind::Cursor,
            cwd.join(".cursorrules"),
            ".cursorrules".into(),
        );
        let rules = cwd.join(".cursor/rules");
        if rules.canonicalize().as_deref().ok() == Some(rules.as_path()) && !sensitive_path(&rules)
        {
            if let Ok(entries) = fs::read_dir(&rules) {
                let mut names: Vec<_> = entries
                    .take(MAX_RULES + 1)
                    .flatten()
                    .map(|e| e.file_name())
                    .collect();
                if names.len() > MAX_RULES {
                    self.files.sources.push(Source::new(
                        ".cursor/rules".into(),
                        rules,
                        "",
                        Status::Skipped,
                    ));
                } else {
                    names.sort();
                    for name in names {
                        if name.to_str().is_some_and(|s| s.ends_with(".mdc")) {
                            self.candidate(
                                Kind::Cursor,
                                rules.join(&name),
                                format!(".cursor/rules/{}", name.to_string_lossy()),
                            );
                        }
                    }
                }
            }
        }
        if self.sections.is_empty() {
            return;
        }
        let mut body = self.sections.join("\n\n");
        let group = match self.winner {
            Some(Kind::Agents) if self.sections.len() > 1 => Some("AGENTS.md (directory chain)"),
            Some(Kind::Cursor) => Some(".cursorrules"),
            _ => None,
        };
        if let Some(label) = group {
            body = truncate_content(body, label, self.cap, label, Some(&mut self.files.warnings))
        }
        self.files.project=format!("# Project Context\n\nThe following project context files have been loaded and should be followed:\n\n{body}");
    }
}

pub fn build_context_files_prompt(config: &ContextConfig) -> ContextFiles {
    if config.hosted || !allowed() {
        return Default::default();
    }
    let mut builder = Builder {
        files: ContextFiles::default(),
        cap: config.max_chars(),
        budget: MAX_INPUT,
        suppressed: false,
        winner: None,
        seen: HashSet::new(),
        sections: vec![],
    };
    if !config.skip_context_files {
        if let Some(dir) = config
            .cwd
            .context_directory(!config.launch_artifact, config.allow_install_tree_fallback)
        {
            builder.suppressed = dir.suppressed;
            builder.discover(&dir.path);
        }
    }
    if !config.skip_soul
        && (!config.skip_context_files || config.load_soul_identity)
        && super::safe_worker_policy::ignore_user_config() == Ok(false)
    {
        if let Some(profile) = config
            .profile
            .as_ref()
            .filter(|p| p.is_absolute())
            .and_then(|p| p.canonicalize().ok())
        {
            builder.budget = MAX_FILE;
            builder.candidate(Kind::Soul, profile.join("SOUL.md"), "SOUL.md".into());
        }
    }
    builder.files
}

/// Host supplied rows have already been authorized by the named registry.
/// Names must be qualified so they cannot capture local file names.
#[derive(Default)]
pub struct IndexOptions {
    pub compact: std::collections::BTreeSet<String>,
    pub description_limit: Option<usize>,
    pub gateway: Vec<(String, String)>,
    pub plugins: Vec<(String, String)>,
}
pub fn build_skills_system_prompt(
    catalog: &super::skill_utils::Catalog,
    options: &IndexOptions,
) -> String {
    use super::skill_utils::{clip_skill_description, valid_identifier, Status, Tier};
    use std::collections::{BTreeMap, BTreeSet};
    let max = options.description_limit.unwrap_or(60).clamp(60, 1024);
    let mut groups = BTreeMap::<&str, BTreeMap<&str, String>>::new();
    let mut listed = BTreeSet::new();
    let mut unresolved = BTreeSet::new();
    for skill in catalog.entries() {
        if !skill.supported || skill.disabled || !skill.offered {
            continue;
        }
        let Some(key) = skill.load_name.as_deref() else {
            if skill.status == Status::Ambiguous {
                unresolved.insert(skill.name.as_str());
            }
            continue;
        };
        let category = if skill.category.is_empty() {
            &skill.relative
        } else {
            &skill.category
        };
        let mut desc = clip_skill_description(&skill.description, max);
        if skill.tier == Tier::Project {
            desc = format!("[project] {desc}").trim_end().into()
        }
        listed.insert(key);
        groups.entry(category).or_default().insert(key, desc);
    }
    for (label, rows) in [("gateway", &options.gateway), ("plugin", &options.plugins)] {
        for (name, desc) in rows {
            let Some((ns, bare)) = name.split_once(':') else {
                continue;
            };
            if ns.is_empty()
                || !ns
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
                || !valid_identifier(bare)
                || !safe_label(name)
                || !listed.insert(name)
            {
                continue;
            }
            let desc = if safe_description(desc) {
                clip_skill_description(desc, max)
            } else {
                String::new()
            };
            groups.entry(label).or_default().insert(name, desc);
        }
    }
    if groups.is_empty() {
        return String::new();
    }
    let mut lines = vec![
        "## Skills".to_string(),
        "Use skill_view(name) to load a relevant skill.".into(),
        "<available_skills>".into(),
    ];
    let mut compact = false;
    for (category, entries) in groups {
        if options
            .compact
            .contains(category.split('/').next().unwrap_or(category))
        {
            compact = true;
            lines.push(format!(
                "  {category} [names only]: {}",
                entries.keys().copied().collect::<Vec<_>>().join(", ")
            ));
            continue;
        }
        let indent = if entries.len() > 1 {
            lines.push(format!("  {category}:"));
            "    "
        } else {
            "  "
        };
        for (key, desc) in entries {
            let suffix = if desc.is_empty() {
                String::new()
            } else {
                format!(": {desc}")
            };
            lines.push(format!("{indent}- {key}{suffix}"))
        }
    }
    lines.push("</available_skills>".into());
    if compact {
        lines.push("Names-only entries are also available through skill_view.".into())
    }
    if !unresolved.is_empty() {
        lines.push(format!(
            "Ambiguous entries require renaming: {}",
            unresolved.into_iter().collect::<Vec<_>>().join(", ")
        ))
    }
    lines.join("\n")
}
pub(super) fn safe_description(s: &str) -> bool {
    !s.contains(['<', '>'])
        && !s.chars().any(|c| c.is_control() && !c.is_whitespace())
        && scan_for_threats(s, "context").is_ok_and(|hits| hits.is_empty())
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[
        Input::new("AMATERAS_ENVIRONMENT_HINT", InputType::Text, None),
        Input::new("AMATERAS_PLATFORM", InputType::Text, None),
        Input::new("AMATERAS_SESSION_PLATFORM", InputType::Text, None),
    ]
};

crate::hermes_cli::config::readers! {
    Config {
        cwd => "",
        timeout => 180,
        host_cwd,
    }
}

pub fn format_steer_marker(text: &str) -> String {
    use crate::session_rules::turns::{STEER_MARKER_CLOSE, STEER_MARKER_OPEN};
    format!("\n\n{STEER_MARKER_OPEN}\n{text}\n{STEER_MARKER_CLOSE}")
}
pub fn steer_user_row(text: &str) -> serde_json::Value {
    serde_json::json!({"role":"user","content":format_steer_marker(text).trim_start(),"display_kind":crate::session_rules::turns::STEER_DISPLAY_KIND})
}

pub fn lookup_backend_fallback_descriptions(key: &str) -> Option<&'static str> {
    match key {
        "docker" => Some("a Docker container (Linux)"),
        "modal" => Some("a Modal sandbox (Linux)"),
        "managed_modal" => Some("a managed Modal sandbox (Linux)"),
        "daytona" => Some("a Daytona workspace (Linux)"),
        "vercel_sandbox" => Some("a Vercel sandbox (Linux)"),
        "ssh" => Some("a remote host reached over SSH (likely Linux)"),
        _ => None,
    }
}

pub fn matches_remote_terminal_backends(value: &str) -> bool {
    matches!(
        value,
        "docker" | "modal" | "daytona" | "ssh" | "vercel_sandbox" | "managed_modal"
    )
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        category || "general",
        conditions || {},
        description => "",
        environments,
        frontmatter_name,
        platforms || [],
        skill_name || "",
    }
    Result {
        output || "",
        returncode,
    }
    Snapshot {
        manifest,
        skills => [],
        version,
    }
}

pub const CONTEXT_FILE_READ_TIMEOUT_SECS: f64 = 5.0;
pub const CLEAN_CONTEXT_DIGESTS_MAX: usize = 128;
pub const MAX_CACHEABLE_CONTEXT_CHARS: usize = 256 * 1024;
pub const CONTEXT_FILE_MAX_CHARS: usize = 20_000;
pub const CONTEXT_TRUNCATE_HEAD_RATIO: f64 = 0.7;
pub const CONTEXT_TRUNCATE_TAIL_RATIO: f64 = 0.2;
pub const CONTEXT_FILE_WINDOW_FRACTION: f64 = 0.06;
pub const CONTEXT_FILE_DYNAMIC_CEILING: usize = 500_000;
pub const SKILLS_PROMPT_CACHE_MAX: usize = 32;
pub const BOOT_HEADER_LIMIT: usize = 512;
pub const BOOT_FILE_LIMIT: usize = 64 * 1024;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Meta {
        description || "",
        frontmatter || {},
        name || "",
    }
}

crate::native::inputs::required! {
    Entry {
        load_name,
        rel,
        root,
        tier,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    AvailableTools {
        web_search ["web_search"],
    }
    Names {
        computer_use ["computer_use"],
        read_window_below ["read_window_below"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Entry {
        frontmatter_name_or_skill_name ["frontmatter_name", "skill_name"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Conditions {
        fallback_for_tools,
        fallback_for_toolsets,
        requires_tools,
        requires_toolsets,
        session_platforms,
    }
    Config {
        cwd => "",
        host_cwd,
        timeout => 180,
    }
    Frontmatter {
        platforms || [],
    }
}

crate::native::inputs::checks! {
    Entry {
        has_skill_name ["skill_name"] truthy,
    }
}

crate::native::inputs::normalized! {
    Meta {
        description_strip ["description"] trim true true => "",
    }
    Result {
        output_strip ["output"] trim false true => "",
    }
}
