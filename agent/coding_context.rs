//! Local project facts. Discovery never runs a project script.
use serde_json::{json, Value};
use std::{
    env, fs,
    io::Read,
    path::{Path, PathBuf},
};

const MARKERS: &[&str] = &[
    "pyproject.toml",
    "setup.py",
    "setup.cfg",
    "requirements.txt",
    "package.json",
    "tsconfig.json",
    "deno.json",
    "Cargo.toml",
    "go.mod",
    "pom.xml",
    "build.gradle",
    "build.gradle.kts",
    "Gemfile",
    "composer.json",
    "mix.exs",
    "pubspec.yaml",
    "CMakeLists.txt",
    "Makefile",
    "Dockerfile",
    "AGENTS.md",
    "CLAUDE.md",
    ".cursorrules",
];
const CONTEXT: &[&str] = &["AGENTS.md", "CLAUDE.md", ".cursorrules"];
const EXTENSIONS: &[&str] = &[
    ".py", ".pyi", ".ipynb", ".js", ".jsx", ".ts", ".tsx", ".mjs", ".cjs", ".go", ".rs", ".java",
    ".kt", ".kts", ".scala", ".rb", ".php", ".c", ".h", ".cc", ".cpp", ".hpp", ".cs", ".swift",
    ".m", ".mm", ".dart", ".ex", ".exs", ".lua", ".sh", ".bash", ".zsh", ".sql", ".vue", ".svelte",
    ".r", ".jl", ".hs", ".clj", ".erl", ".pl",
];
const SKIP: &[&str] = &[
    ".git",
    "node_modules",
    "venv",
    ".venv",
    "__pycache__",
    "dist",
    "build",
    "target",
    ".next",
    ".turbo",
    "vendor",
];
const TARGETS: &[&str] = &[
    "test",
    "tests",
    "lint",
    "typecheck",
    "check",
    "build",
    "fmt",
    "format",
];
const PY: &[(&str, &str)] = &[
    ("uv.lock", "uv"),
    ("poetry.lock", "poetry"),
    ("Pipfile.lock", "pipenv"),
];
const JS: &[(&str, &str)] = &[
    ("pnpm-lock.yaml", "pnpm"),
    ("bun.lockb", "bun"),
    ("bun.lock", "bun"),
    ("yarn.lock", "yarn"),
    ("package-lock.json", "npm"),
];

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ProjectFacts {
    pub manifests: Vec<String>,
    pub package_managers: Vec<String>,
    pub verify_commands: Vec<String>,
    pub context_files: Vec<String>,
}

fn read_small(file: &Path) -> String {
    const LIMIT: u64 = 256 * 1024;
    let mut buf = Vec::new();
    if file.is_symlink()
        || !file.is_file()
        || fs::File::open(file)
            .and_then(|f| f.take(LIMIT + 1).read_to_end(&mut buf))
            .is_err()
        || buf.len() > LIMIT as usize
    {
        return String::new();
    }
    String::from_utf8_lossy(&buf)
        .trim_start_matches('\u{feff}')
        .to_owned()
}

pub fn detect_project_facts(root: &Path) -> ProjectFacts {
    let file = |name: &str| root.join(name).is_file();
    let mut facts = ProjectFacts::default();
    for &name in MARKERS {
        if file(name) {
            if CONTEXT.contains(&name) {
                facts.context_files.push(name.into());
            } else {
                facts.manifests.push(name.into());
            }
        }
    }
    for &(lock, pm) in PY.iter().chain(JS) {
        if file(lock) && !facts.package_managers.iter().any(|s| s == pm) {
            facts.package_managers.push(pm.into());
        }
    }
    let verify = &mut facts.verify_commands;
    if file("scripts/run_tests.sh") {
        verify.push("scripts/run_tests.sh".into());
    }
    if let Ok(package) = serde_json::from_str::<Value>(&read_small(&root.join("package.json"))) {
        let pm = JS
            .iter()
            .find(|(lock, _)| file(lock))
            .map_or("npm", |p| p.1);
        for &name in TARGETS {
            if package["scripts"].get(name).is_some() {
                verify.push(format!("{pm} run {name}"));
            }
        }
    }
    if file("pytest.ini") || read_small(&root.join("pyproject.toml")).contains("[tool.pytest") {
        verify.push("pytest".into());
    }
    let make = read_small(&root.join("Makefile"));
    for &name in TARGETS {
        if make.lines().any(|l| {
            l.strip_prefix(name)
                .is_some_and(|rest| rest.trim_start().starts_with(':'))
        }) {
            verify.push(format!("make {name}"));
        }
    }
    verify.truncate(8);
    facts
}

pub fn verify_commands(root: &Path) -> Vec<String> {
    detect_project_facts(root).verify_commands
}

fn home() -> Option<PathBuf> {
    env::var_os("HOME")
        .or_else(|| env::var_os("USERPROFILE"))
        .and_then(|p| fs::canonicalize(p).ok())
}

fn marker_root(cwd: &Path) -> Option<PathBuf> {
    let home = home();
    let tmp = env::temp_dir().canonicalize().ok();
    cwd.ancestors()
        .take(7)
        .find(|&p| {
            Some(p) != home.as_deref()
                && Some(p) != tmp.as_deref()
                && MARKERS.iter().any(|name| p.join(name).exists())
        })
        .map(Path::to_owned)
}

pub fn workspace_root(cwd: &Path) -> Option<PathBuf> {
    let dir = cwd.canonicalize().ok()?;
    dir.ancestors()
        .find(|p| p.join(".git").exists())
        .map(Path::to_owned)
        .or_else(|| marker_root(&dir))
}

pub fn project_facts_for(cwd: &Path) -> Option<Value> {
    let root = workspace_root(cwd)?;
    let facts = detect_project_facts(&root);
    Some(json!({
        "root":root.to_string_lossy(), "manifests":facts.manifests,
        "packageManagers":facts.package_managers, "verifyCommands":facts.verify_commands,
        "contextFiles":facts.context_files
    }))
}

fn has_code(root: &Path) -> bool {
    let mut pending = vec![root.to_owned()];
    let mut count = 0;
    while let Some(dir) = pending.pop() {
        for file in fs::read_dir(&dir).into_iter().flatten().flatten() {
            count += 1;
            if count > 500 {
                return false;
            }
            let Ok(kind) = file.file_type() else { continue };
            let name = file.file_name().to_string_lossy().to_string();
            if kind.is_file()
                && file
                    .path()
                    .extension()
                    .and_then(|s| s.to_str())
                    .is_some_and(|ext| {
                        EXTENSIONS.contains(&format!(".{}", ext.to_ascii_lowercase()).as_str())
                    })
            {
                return true;
            }
            if kind.is_dir()
                && dir == root
                && !name.starts_with('.')
                && !SKIP.contains(&name.as_str())
            {
                pending.push(file.path());
            }
        }
    }
    false
}

pub fn is_coding_context(cwd: &Path, platform: &str, mode: &str) -> bool {
    match mode.trim().to_ascii_lowercase().as_str() {
        "off" | "false" | "0" | "no" => return false,
        "on" | "true" | "1" | "yes" => return true,
        _ => {}
    }
    if !matches!(
        platform.trim().to_ascii_lowercase().as_str(),
        "" | "cli" | "desktop" | "acp" | "tui"
    ) {
        return false;
    }
    let Ok(dir) = cwd.canonicalize() else {
        return false;
    };
    marker_root(&dir).is_some()
        || workspace_root(&dir)
            .is_some_and(|p| Some(p.as_path()) != home().as_deref() && has_code(&p))
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    pub struct ContextProfile {
        name: String,
        toolset: Option<String> => null,
        guidance: String => "",
        model_hint: Option<String> => null,
        compact_skill_categories: Vec<String> => [],
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    ProjectFacts {
        manifests,
        package_managers,
        verify_commands,
        context_files,
    }
}

crate::native::records::snapshot! {
    pub struct RuntimeMode {
        profile [nested]: ContextProfile,
        surface: String,
        cwd: std::path::PathBuf,
        config_mode: String => "auto",
        model: Option<String> => null,
        instructions: String => "",
    }
}

impl RuntimeMode {
    pub fn is_coding(&self) -> bool {
        self.profile.name == "coding"
    }
    pub fn toolset_selection(&self, config: &Value) -> Option<Vec<String>> {
        if self.config_mode != "focus" {
            return None;
        }
        let mut names: Vec<_> = crate::tools::toolsets::enabled_mcp_server_names(config)
            .into_iter()
            .collect();
        names.sort();
        names.insert(0, self.profile.toolset.clone()?);
        Some(names)
    }
    pub fn compact_skill_categories(&self) -> std::collections::BTreeSet<&str> {
        if !self.is_coding() || self.config_mode != "focus" {
            return Default::default();
        }
        self.profile
            .compact_skill_categories
            .iter()
            .map(String::as_str)
            .collect()
    }
    /// Keep the session's pinned workspace separate from the cacheable brief.
    pub fn system_prompt_parts(
        &self,
        tools: Option<&[&str]>,
        workspace: &str,
    ) -> (Vec<String>, Vec<String>, Vec<String>) {
        if !self.is_coding() {
            return Default::default();
        }
        let mut prefix = vec![];
        let mut brief = self.profile.guidance.clone();
        if !brief.is_empty() {
            if tools.is_some_and(|items| !items.contains(&"todo_list")) {
                brief=brief.replace("- Track multi-step work with `todo_list`. Reference code as `path:line` instead of pasting whole files.","- Reference code as `path:line` instead of pasting whole files.");
            }
            let model = self
                .model
                .as_deref()
                .unwrap_or_default()
                .to_ascii_lowercase();
            if ["gpt", "codex"].iter().any(|s| model.contains(s)) {
                brief.push_str("\n- Edit format: author new files with `write_file`; for edits to existing code send `patch` a V4A diff in its `patch` argument — including single-file edits. It's the edit format you handle most reliably.");
            } else if [
                "claude", "sonnet", "opus", "haiku", "gemini", "gemma", "deepseek", "qwen", "kimi",
                "glm", "grok", "hermes", "llama", "mistral", "devstral", "minimax",
            ]
            .iter()
            .any(|s| model.contains(s))
            {
                brief.push_str("\n- Edit format: author new files with `write_file`; for edits to existing code prefer `patch` with `old_string`/`new_string` — match a unique snippet and swap it. Reach for a V4A diff in its `patch` argument only when an edit genuinely spans several files at once.");
            }
            prefix.push(brief);
        }
        let snapshot = (!workspace.is_empty())
            .then(|| workspace.to_owned())
            .into_iter()
            .collect();
        let trailing = (!self.instructions.is_empty())
            .then(|| {
                format!(
                    "Operator instructions (from config):\n{}",
                    self.instructions
                )
            })
            .into_iter()
            .collect();
        (prefix, snapshot, trailing)
    }
}

pub const CODE_SCAN_MAX_ENTRIES: usize = 500;
pub const MAX_VERIFY_COMMANDS: usize = 8;
pub const MAX_FACT_FILE_BYTES: usize = 256 * 1024;
pub const GIT_TIMEOUT: f64 = 2.5;

crate::native::inputs::required! {
    Branch {
        ahead,
        upstream,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    ValidToolNames {
        todo_list ["todo_list"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Branch {
        ahead => "0",
        behind => "0",
        head => "",
        upstream,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordered_and_bounded_detection() {
        let t = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = env::temp_dir().join(format!("facts-{}-{t}", std::process::id()));
        fs::create_dir_all(root.join("scripts")).unwrap();
        for name in [
            "scripts/run_tests.sh",
            "uv.lock",
            "bun.lock",
            "bun.lockb",
            "pytest.ini",
            "AGENTS.md",
        ] {
            fs::write(root.join(name), "").unwrap();
        }
        fs::write(
            root.join("package.json"),
            r#"{"scripts":{"lint":"","test":"","other":""}}"#,
        )
        .unwrap();
        fs::write(
            root.join("Makefile"),
            " tests:\ntest :\ncheck:\nfmt:\nbuild:\nformat:\n",
        )
        .unwrap();
        let facts = detect_project_facts(&root);
        assert_eq!(facts.package_managers, ["uv", "bun"]);
        assert_eq!(facts.context_files, ["AGENTS.md"]);
        assert_eq!(
            facts.verify_commands,
            [
                "scripts/run_tests.sh",
                "bun run test",
                "bun run lint",
                "pytest",
                "make test",
                "make check",
                "make build",
                "make fmt"
            ]
        );
        assert!(!is_coding_context(&root, "slack", "auto"));
        assert!(is_coding_context(&root, "cli", "auto"));
        fs::remove_dir_all(root).unwrap();
    }
}
