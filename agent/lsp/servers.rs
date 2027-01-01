//! Server selection and read-only launch plans.
use super::{compat, install, workspace};
use serde_json::{json, Value};
use std::{
    env, fs,
    path::{Path, PathBuf},
};

pub const UNTRUSTED_SAFE_SERVERS: &[&str] = &[
    "ty",
    "pyright",
    "tsrs",
    "typescript",
    "svelte-language-server",
    "bash-language-server",
    "yaml-language-server",
    "dockerfile-ls",
    "intelephense",
    "clangd",
];

#[derive(Default)]
pub struct ServerContext {
    pub home: PathBuf,
    pub trusted: bool,
    pub config: Value,
    pub node_env: Value,
    pub python: Option<PathBuf>,
}
pub struct SpawnSpec {
    pub command: Vec<String>,
    pub workspace_root: PathBuf,
    pub cwd: PathBuf,
    pub env: Value,
    pub initialization_options: Value,
    pub seed_diagnostics_on_first_push: bool,
}
#[derive(Clone, Default)]
pub struct ServerDef {
    pub server_id: String,
    pub extensions: Vec<String>,
    pub description: String,
    pub markers: Vec<String>,
    pub which: Vec<String>,
    pub args: Vec<String>,
    pub excludes_deno: bool,
    pub multi_root: bool,
    pub seed_first_push: bool,
    pub language_id: String,
    pub defers_to: String,
    pub custom: bool,
}
fn builtin(
    id: &str,
    desc: &str,
    ext: &[&str],
    markers: &[&str],
    bins: &[&str],
    args: &[&str],
    js: bool,
) -> ServerDef {
    let strings = |s: &[&str]| s.iter().map(|v| v.to_string()).collect::<Vec<_>>();
    ServerDef {
        server_id: id.into(),
        extensions: strings(ext),
        description: desc.into(),
        markers: strings(markers),
        which: strings(bins),
        args: strings(args),
        excludes_deno: js,
        multi_root: matches!(id, "ty" | "pyright"),
        seed_first_push: id == "typescript",
        defers_to: match id {
            "ty" => "pyright",
            "tsrs" => "typescript",
            _ => "",
        }
        .into(),
        ..Default::default()
    }
}
pub fn servers() -> Vec<ServerDef> {
    vec![
        builtin(
            "ty",
            "Python — Astral ty",
            &[".py", ".pyi"],
            &[
                "pyproject.toml",
                "setup.py",
                "setup.cfg",
                "requirements.txt",
                "Pipfile",
                "pyrightconfig.json",
            ],
            &["ty"],
            &["server"],
            false,
        ),
        builtin(
            "pyright",
            "Python — Microsoft pyright",
            &[".py", ".pyi"],
            &[
                "pyproject.toml",
                "setup.py",
                "setup.cfg",
                "requirements.txt",
                "Pipfile",
                "pyrightconfig.json",
            ],
            &["pyright-langserver", "pyright"],
            &["--stdio"],
            false,
        ),
        builtin(
            "tsrs",
            "JavaScript/TypeScript — tsrs (TypeScript 7 checker in Rust)",
            &[".ts", ".tsx", ".js", ".jsx", ".mjs", ".cjs", ".mts", ".cts"],
            &[
                "package-lock.json",
                "bun.lockb",
                "bun.lock",
                "pnpm-lock.yaml",
                "yarn.lock",
                "package.json",
                "tsconfig.json",
            ],
            &["tsrs"],
            &["--lsp", "--stdio"],
            true,
        ),
        builtin(
            "typescript",
            "JavaScript/TypeScript — typescript-language-server",
            &[".ts", ".tsx", ".js", ".jsx", ".mjs", ".cjs", ".mts", ".cts"],
            &[
                "package-lock.json",
                "bun.lockb",
                "bun.lock",
                "pnpm-lock.yaml",
                "yarn.lock",
                "package.json",
                "tsconfig.json",
            ],
            &["typescript-language-server"],
            &["--stdio"],
            true,
        ),
        builtin(
            "vue-language-server",
            "Vue.js — @vue/language-server",
            &[".vue"],
            &[
                "package-lock.json",
                "bun.lockb",
                "bun.lock",
                "pnpm-lock.yaml",
                "yarn.lock",
                "package.json",
                "tsconfig.json",
            ],
            &["vue-language-server"],
            &["--stdio"],
            true,
        ),
        builtin(
            "svelte-language-server",
            "Svelte — svelte-language-server",
            &[".svelte"],
            &[
                "package-lock.json",
                "bun.lockb",
                "bun.lock",
                "pnpm-lock.yaml",
                "yarn.lock",
                "package.json",
                "tsconfig.json",
            ],
            &["svelteserver", "svelte-language-server"],
            &["--stdio"],
            true,
        ),
        builtin(
            "astro-language-server",
            "Astro — @astrojs/language-server",
            &[".astro"],
            &[
                "package-lock.json",
                "bun.lockb",
                "bun.lock",
                "pnpm-lock.yaml",
                "yarn.lock",
                "package.json",
                "tsconfig.json",
            ],
            &["astro-ls", "astro-language-server"],
            &["--stdio"],
            true,
        ),
        builtin(
            "gopls",
            "Go — gopls",
            &[".go"],
            &["go.work", "go.mod", "go.sum"],
            &["gopls"],
            &[],
            false,
        ),
        builtin(
            "rust-analyzer",
            "Rust — rust-analyzer",
            &[".rs"],
            &["Cargo.toml", "Cargo.lock"],
            &["rust-analyzer"],
            &[],
            false,
        ),
        builtin(
            "clangd",
            "C/C++ — clangd",
            &[".c", ".cpp", ".cc", ".cxx", ".h", ".hh", ".hpp", ".hxx"],
            &["compile_commands.json", "compile_flags.txt", ".clangd"],
            &["clangd"],
            &["--background-index", "--clang-tidy"],
            false,
        ),
        builtin(
            "bash-language-server",
            "Bash — bash-language-server",
            &[".sh", ".bash", ".zsh", ".ksh"],
            &[],
            &["bash-language-server"],
            &["start"],
            false,
        ),
        builtin(
            "yaml-language-server",
            "YAML — yaml-language-server",
            &[".yaml", ".yml"],
            &[],
            &["yaml-language-server"],
            &["--stdio"],
            false,
        ),
        builtin(
            "lua-language-server",
            "Lua — emmylua_ls or lua-language-server",
            &[".lua"],
            &[
                ".emmyrc.json",
                ".luarc.json",
                ".luarc.jsonc",
                ".luacheckrc",
                ".stylua.toml",
                "stylua.toml",
                "selene.toml",
                "selene.yml",
            ],
            &["emmylua_ls", "lua-language-server"],
            &[],
            false,
        ),
        builtin(
            "laravel-lsp",
            "Laravel Blade — laravel-lsp (manual: composer global require laravel/lsp)",
            &[".blade.php"],
            &["artisan", "composer.json", "composer.lock"],
            &["laravel-lsp"],
            &["lsp"],
            false,
        ),
        builtin(
            "intelephense",
            "PHP — intelephense",
            &[".php"],
            &["composer.json", "composer.lock", ".php-version"],
            &["intelephense"],
            &["--stdio"],
            false,
        ),
        builtin(
            "ocaml-lsp",
            "OCaml — ocaml-lsp",
            &[".ml", ".mli"],
            &["dune-project", "dune-workspace", ".merlin", "opam"],
            &["ocamllsp"],
            &[],
            false,
        ),
        builtin(
            "dockerfile-ls",
            "Dockerfile — dockerfile-language-server-nodejs",
            &[".dockerfile", "Dockerfile"],
            &[],
            &["docker-langserver"],
            &["--stdio"],
            false,
        ),
        builtin(
            "terraform-ls",
            "Terraform — terraform-ls",
            &[".tf", ".tfvars"],
            &[".terraform.lock.hcl", "terraform.tfstate"],
            &["terraform-ls"],
            &["serve"],
            false,
        ),
        builtin(
            "dart",
            "Dart — built-in language server",
            &[".dart"],
            &["pubspec.yaml", "analysis_options.yaml"],
            &["dart"],
            &["language-server", "--lsp"],
            false,
        ),
        builtin(
            "haskell-language-server",
            "Haskell — haskell-language-server",
            &[".hs", ".lhs"],
            &["stack.yaml", "cabal.project", "hie.yaml"],
            &["haskell-language-server-wrapper", "haskell-language-server"],
            &["--lsp"],
            false,
        ),
        builtin(
            "julia",
            "Julia — LanguageServer.jl",
            &[".jl"],
            &["Project.toml", "Manifest.toml"],
            &["julia"],
            &[
                "--startup-file=no",
                "--history-file=no",
                "-e",
                "using LanguageServer; runserver()",
            ],
            false,
        ),
        builtin(
            "clojure-lsp",
            "Clojure — clojure-lsp",
            &[".clj", ".cljs", ".cljc", ".edn"],
            &[
                "deps.edn",
                "project.clj",
                "shadow-cljs.edn",
                "bb.edn",
                "build.boot",
            ],
            &["clojure-lsp"],
            &["listen"],
            false,
        ),
        builtin(
            "nixd",
            "Nix — nixd",
            &[".nix"],
            &["flake.nix"],
            &["nixd"],
            &[],
            false,
        ),
        builtin(
            "zls",
            "Zig — zls",
            &[".zig", ".zon"],
            &["build.zig"],
            &["zls"],
            &[],
            false,
        ),
        builtin(
            "gleam",
            "Gleam — built-in language server",
            &[".gleam"],
            &["gleam.toml"],
            &["gleam"],
            &["lsp"],
            false,
        ),
        builtin(
            "elixir-ls",
            "Elixir — elixir-ls",
            &[".ex", ".exs"],
            &["mix.exs", "mix.lock"],
            &["elixir-ls", "language_server.sh"],
            &[],
            false,
        ),
        builtin(
            "prisma",
            "Prisma — built-in language server",
            &[".prisma"],
            &["schema.prisma", "prisma/schema.prisma"],
            &["prisma"],
            &["language-server"],
            false,
        ),
        builtin(
            "kotlin-language-server",
            "Kotlin — kotlin-language-server",
            &[".kt", ".kts"],
            &[
                "settings.gradle",
                "settings.gradle.kts",
                "build.gradle",
                "build.gradle.kts",
                "pom.xml",
            ],
            &["kotlin-language-server"],
            &[],
            false,
        ),
        builtin(
            "jdtls",
            "Java — Eclipse JDT Language Server",
            &[".java"],
            &[
                "pom.xml",
                "build.gradle",
                "build.gradle.kts",
                ".project",
                ".classpath",
                "settings.gradle",
            ],
            &["jdtls"],
            &[],
            false,
        ),
        builtin(
            "powershell",
            "PowerShell — PowerShellEditorServices (manual bundle)",
            &[".ps1", ".psm1", ".psd1"],
            &["PSScriptAnalyzerSettings.psd1"],
            &["pwsh", "powershell"],
            &[],
            false,
        ),
    ]
}
fn extension(path: &Path) -> String {
    let base = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or_default();
    if base.to_ascii_lowercase().ends_with(".blade.php") {
        return ".blade.php".into();
    }
    path.extension()
        .and_then(|s| s.to_str())
        .map(|s| format!(".{}", s.to_lowercase()))
        .unwrap_or_else(|| base.into())
}
pub fn language_id_for(path: &Path, srv: Option<&ServerDef>) -> String {
    if let Some(s) = srv.filter(|s| !s.language_id.is_empty()) {
        return s.language_id.clone();
    }
    match extension(path).as_str() {
        ".py" | ".pyi" => "python",
        ".ts" | ".mts" | ".cts" => "typescript",
        ".tsx" => "typescriptreact",
        ".js" | ".mjs" | ".cjs" => "javascript",
        ".jsx" => "javascriptreact",
        ".vue" => "vue",
        ".svelte" => "svelte",
        ".astro" => "astro",
        ".go" => "go",
        ".rs" => "rust",
        ".rb" | ".rake" | ".gemspec" | ".ru" => "ruby",
        ".c" | ".h" => "c",
        ".cc" | ".cpp" | ".cxx" | ".hh" | ".hpp" | ".hxx" => "cpp",
        ".cs" | ".csx" => "csharp",
        ".fs" | ".fsi" | ".fsx" => "fsharp",
        ".swift" => "swift",
        ".java" => "java",
        ".kt" | ".kts" => "kotlin",
        ".yaml" | ".yml" => "yaml",
        ".json" => "json",
        ".jsonc" => "jsonc",
        ".lua" => "lua",
        ".php" => "php",
        ".blade.php" => "blade",
        ".prisma" => "prisma",
        ".dart" => "dart",
        ".ml" | ".mli" => "ocaml",
        ".sh" | ".bash" | ".zsh" => "shellscript",
        ".tf" | ".tfvars" => "terraform",
        ".tex" => "latex",
        ".bib" => "bibtex",
        ".gleam" => "gleam",
        ".clj" | ".cljc" | ".edn" => "clojure",
        ".cljs" => "clojurescript",
        ".nix" => "nix",
        ".typ" | ".typc" => "typst",
        ".hs" | ".lhs" => "haskell",
        ".jl" => "julia",
        ".ex" | ".exs" => "elixir",
        ".zig" | ".zon" => "zig",
        ".dockerfile" => "dockerfile",
        ".ps1" | ".psm1" | ".psd1" => "powershell",
        _ => "plaintext",
    }
    .to_owned()
}
pub fn servers_for_file<'a>(path: &Path, list: &'a [ServerDef]) -> Vec<&'a ServerDef> {
    list.iter().filter(|s| s.matches(path)).collect()
}
pub fn find_server_for_file<'a>(path: &Path, list: &'a [ServerDef]) -> Option<&'a ServerDef> {
    list.iter().find(|s| s.matches(path))
}
fn strings(v: &Value) -> Option<Vec<String>> {
    let list = v.as_array().filter(|a| !a.is_empty())?;
    list.iter()
        .map(|s| s.as_str().filter(|s| !s.is_empty()).map(str::to_owned))
        .collect()
}
pub fn custom_servers(cfg: &Value) -> Vec<ServerDef> {
    let builtins = servers();
    cfg.as_object()
        .into_iter()
        .flatten()
        .filter_map(|(id, c)| {
            if builtins.iter().any(|s| s.server_id == *id) {
                return None;
            }
            let mut command = strings(&c["command"])?;
            let mut extensions = strings(&c["extensions"])?;
            for e in &mut extensions {
                if e.starts_with('.') {
                    *e = e.to_lowercase();
                }
            }
            Some(ServerDef {
                server_id: id.clone(),
                extensions,
                which: vec![command.remove(0)],
                args: command,
                markers: strings(&c["root_markers"]).unwrap_or_default(),
                custom: true,
                description: c["description"]
                    .as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| format!("{id} — custom (lsp.servers)")),
                language_id: c["language_id"].as_str().unwrap_or_default().into(),
                ..Default::default()
            })
        })
        .collect()
}
fn merge(base: &mut Value, extra: &Value) {
    if !base.is_object() {
        *base = json!({});
    }
    if let (Some(dest), Some(src)) = (base.as_object_mut(), extra.as_object()) {
        dest.extend(src.clone());
    }
}
fn modules(bin: &Path) -> Option<PathBuf> {
    bin.canonicalize()
        .ok()?
        .ancestors()
        .find(|p| p.ends_with("node_modules"))
        .map(Path::to_owned)
}
fn tsrs_native(bin: &Path) -> Option<PathBuf> {
    let os = match env::consts::OS {
        "linux" => "linux",
        "windows" => "win32",
        "macos" => "darwin",
        _ => return None,
    };
    let arch = match env::consts::ARCH {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        _ => return None,
    };
    let base = modules(bin)?.join("@tsrs");
    ["", "-gnu", "-musl"]
        .iter()
        .map(|s| {
            base.join(format!("{os}-{arch}{s}")).join(if cfg!(windows) {
                "tsrs.exe"
            } else {
                "tsrs"
            })
        })
        .find(|p| install::executable(p))
}

impl ServerDef {
    pub fn matches(&self, path: &Path) -> bool {
        self.extensions.contains(&extension(path))
    }
    pub fn declines(&self, root: &Path) -> bool {
        match self.server_id.as_str() {
            "ty" => compat::project_configures_pyright(root),
            "tsrs" => compat::tsconfig_needs_typescript6(root),
            _ => false,
        }
    }
    pub fn resolve_root(&self, path: &Path, ws: &Path) -> Option<PathBuf> {
        if self.markers.is_empty() {
            return Some(ws.to_owned());
        }
        let markers: Vec<_> = self.markers.iter().map(String::as_str).collect();
        let ceiling = if self.server_id == "nixd" {
            None
        } else {
            ws.parent()
        };
        let excludes: &[&str] = if self.excludes_deno {
            &["deno.json", "deno.jsonc"]
        } else {
            &[]
        };
        let found = workspace::nearest_root(path, &markers, excludes, ceiling);
        if found.is_none()
            && self.excludes_deno
            && workspace::nearest_root(path, &markers, &[], ceiling).is_some()
        {
            return None;
        }
        Some(found.unwrap_or_else(|| ws.to_owned()))
    }
    pub fn binary(&self, ctx: &ServerContext) -> Option<PathBuf> {
        if self.server_id != "powershell" {
            if let Some(p) = ctx.config[self.server_id.as_str()]["command"][0]
                .as_str()
                .map(PathBuf::from)
                .filter(|p| p.is_absolute() && install::executable(p))
            {
                return Some(p);
            }
        }
        self.which
            .iter()
            .find_map(|n| {
                if self.custom && n.starts_with("~/") {
                    return install::which(workspace::normalize_path(Path::new(n)).to_str()?);
                }
                install::which(n)
            })
            .or_else(|| {
                self.which
                    .iter()
                    .find_map(|name| install::existing_binary(&ctx.home, name))
            })
    }
    pub fn build_spawn(&self, root: &Path, ctx: &ServerContext) -> Option<SpawnSpec> {
        let id = self.server_id.as_str();
        if !ctx.home.is_absolute()
            || (!ctx.trusted && (self.custom || !UNTRUSTED_SAFE_SERVERS.contains(&id)))
        {
            return None;
        }
        let cfg = &ctx.config[id];
        if cfg["disabled"] == true {
            return None;
        }
        let mut bin = self.binary(ctx)?;
        let mut init = json!({});
        let mut env_vars = ctx.node_env.clone();
        let mut args = self.args.clone();
        let opts = &cfg["initialization_options"];
        match id {
            "ty" if !ctx.trusted => init = json!({"untrustedWorkspace":true}),
            "svelte-language-server" if !ctx.trusted => init = json!({"isTrusted":false}),
            "intelephense" => init = json!({"telemetry":{"enabled":false}}),
            "terraform-ls" => {
                init = json!({"experimentalFeatures":{"prefillRequiredFields":true,"validateOnSave":true}})
            }
            "bash-language-server" => {
                let configured = opts["shellcheckPath"]
                    .as_str()
                    .or_else(|| opts["bashIde"]["shellcheckPath"].as_str());
                if !configured.is_some_and(|s| install::executable(Path::new(s))) {
                    install::which("shellcheck")?;
                }
            }
            "pyright" => {
                if bin.file_stem().and_then(|s| s.to_str()) == Some("pyright") {
                    let mut other = bin.with_file_name("pyright-langserver");
                    if let Some(ext) = bin.extension() {
                        other.set_extension(ext);
                    }
                    if install::executable(&other) {
                        bin = other;
                    }
                }
                let mut venvs: Vec<_> = env::var_os("VIRTUAL_ENV")
                    .filter(|s| !s.is_empty())
                    .map(PathBuf::from)
                    .into_iter()
                    .collect();
                if ctx.trusted {
                    venvs.extend([root.join(".venv"), root.join("venv")]);
                }
                let python = venvs
                    .iter()
                    .flat_map(|v| {
                        ["bin/python", "bin/python3", "Scripts/python.exe"].map(|s| v.join(s))
                    })
                    .find(|p| p.is_file())
                    .or_else(|| ctx.python.clone());
                if let Some(py) = python {
                    init = json!({"python":{"pythonPath":py}});
                }
            }
            "tsrs" if cfg["command"].is_null() => {
                if let Some(native) = tsrs_native(&bin) {
                    bin = native;
                }
            }
            "typescript" | "vue-language-server" if !ctx.trusted || id == "vue-language-server" => {
                let mut trees: Vec<_> = modules(&bin).into_iter().collect();
                trees.push(ctx.home.join("lsp/node_modules"));
                if ctx.trusted {
                    trees.push(root.join("node_modules"));
                }
                let sdk = trees
                    .iter()
                    .map(|t| t.join("typescript/lib"))
                    .find(|d| d.join("typescript.js").is_file())?;
                if id == "typescript" {
                    init = json!({"tsserver":{"path":sdk}});
                } else {
                    let major = trees.iter().find_map(|d| {
                        let raw =
                            fs::read_to_string(d.join("@vue/language-server/package.json")).ok()?;
                        let data: Value =
                            serde_json::from_str(raw.trim_start_matches('\u{feff}')).ok()?;
                        data["version"]
                            .as_str()?
                            .split('.')
                            .next()?
                            .parse::<u32>()
                            .ok()
                    });
                    if major.is_some_and(|m| m >= 3) {
                        return None;
                    }
                    init = json!({"typescript":{"tsdk":sdk},"vue":{"hybridMode":false}});
                }
            }
            "powershell" => {
                let candidates = [
                    cfg["command"][0].as_str().map(PathBuf::from),
                    opts["bundlePath"].as_str().map(PathBuf::from),
                    env::var_os("PSES_BUNDLE_PATH").map(PathBuf::from),
                    Some(ctx.home.join("lsp/PowerShellEditorServices")),
                ];
                let script = candidates
                    .into_iter()
                    .flatten()
                    .flat_map(|d| {
                        [
                            d.join("PowerShellEditorServices/Start-EditorServices.ps1"),
                            d.join("Start-EditorServices.ps1"),
                        ]
                    })
                    .find(|p| p.is_file())?;
                let bundle = script.parent()?.parent()?;
                let session = ctx.home.join("lsp/pses");
                let log = session.join("pses.log");
                let info = session.join(format!("pses-session-{}.json", std::process::id()));
                args = [
                    "-NoLogo",
                    "-NoProfile",
                    "-NonInteractive",
                    "-File",
                    script.to_str()?,
                    "-BundledModulesPath",
                    bundle.to_str()?,
                    "-LogPath",
                    log.to_str()?,
                    "-SessionDetailsPath",
                    info.to_str()?,
                    "-HostName",
                    "Amateras",
                    "-HostProfileId",
                    "amateras",
                    "-HostVersion",
                    "1.0.0",
                    "-Stdio",
                    "-LogLevel",
                    "Normal",
                ]
                .map(str::to_owned)
                .to_vec();
                env_vars = json!({});
            }
            _ => {}
        }
        merge(&mut init, opts);
        if id == "powershell" {
            init.as_object_mut()?.remove("bundlePath");
        }
        merge(&mut env_vars, &cfg["env"]);
        let mut command = vec![bin.to_str()?.to_owned()];
        command.extend(args);
        Some(SpawnSpec {
            command,
            workspace_root: root.into(),
            cwd: root.into(),
            env: env_vars,
            initialization_options: init,
            seed_diagnostics_on_first_push: self.seed_first_push,
        })
    }
}
pub fn resolve_command(
    server: &ServerDef,
    root: &Path,
    ctx: &ServerContext,
) -> Option<Vec<String>> {
    Some(server.build_spawn(root, ctx)?.command)
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[
        Input::new("PSES_BUNDLE_PATH", InputType::Text, None),
        Input::new("VIRTUAL_ENV", InputType::Text, None),
    ]
};

crate::hermes_cli::config::readers! {
    Cfg {
        command,
        extensions,
        root_markers,
        description,
        language_id,
    }
}

crate::native::records::record! {
    SpawnSpec {
        command,
        workspace_root,
        cwd,
        env => {},
        initialization_options => {},
        seed_diagnostics_on_first_push => false,
    }
}

pub fn lookup_npm_arch(key: &str) -> Option<&'static str> {
    match key {
        "amd64" => Some("x64"),
        "arm64" => Some("arm64"),
        _ => None,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Cfg {
        language_id || "",
    }
}

crate::native::inputs::required! {
    Init {
        bundle_path ["bundlePath"],
    }
    InitOverrides {
        powershell,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Cfg {
        extensions ["extensions"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cfg {
        command,
        description,
        extensions,
        root_markers,
    }
    Init {
        bash_ide ["bashIde"] || {},
        bundle_path ["bundlePath"],
        shellcheck_path ["shellcheckPath"],
    }
}
