//! Read-only probes and explicit install plans for a trusted host.
use serde_json::{json, Value};
use std::{
    env,
    path::{Path, PathBuf},
};

pub const TYPESCRIPT_SDK_PKG: &str = "typescript@6.0.3";
/// Id, strategy, pinned package, binary, needs TypeScript SDK.
pub const INSTALL_RECIPES: &[(&str, &str, &str, &str, bool)] = &[
    ("ty", "pip", "ty==0.0.112", "ty", false),
    (
        "pyright",
        "npm",
        "pyright@1.1.414",
        "pyright-langserver",
        false,
    ),
    ("tsrs", "npm", "tsrs@7.1.0-beta.tsrs3", "tsrs", false),
    (
        "typescript-language-server",
        "npm",
        "typescript-language-server@6.0.2",
        "typescript-language-server",
        true,
    ),
    (
        "@vue/language-server",
        "npm",
        "@vue/language-server@2.2.12",
        "vue-language-server",
        true,
    ),
    (
        "svelte-language-server",
        "npm",
        "svelte-language-server@0.18.5",
        "svelteserver",
        false,
    ),
    (
        "@astrojs/language-server",
        "npm",
        "@astrojs/language-server@2.17.3",
        "astro-ls",
        false,
    ),
    (
        "yaml-language-server",
        "npm",
        "yaml-language-server@2.0.0",
        "yaml-language-server",
        false,
    ),
    (
        "bash-language-server",
        "npm",
        "bash-language-server@5.8.1",
        "bash-language-server",
        false,
    ),
    (
        "intelephense",
        "npm",
        "intelephense@1.18.5",
        "intelephense",
        false,
    ),
    (
        "dockerfile-language-server-nodejs",
        "npm",
        "dockerfile-language-server-nodejs@0.15.0",
        "docker-langserver",
        false,
    ),
    (
        "gopls",
        "go",
        "golang.org/x/tools/gopls@v0.24.0",
        "gopls",
        false,
    ),
    ("rust-analyzer", "manual", "", "rust-analyzer", false),
    ("clangd", "manual", "", "clangd", false),
    (
        "lua-language-server",
        "manual",
        "",
        "lua-language-server",
        false,
    ),
    ("laravel-lsp", "manual", "", "laravel-lsp", false),
    ("powershell", "manual", "", "pwsh", false),
];
pub fn recipe_pkg_for(id: &str) -> &str {
    match id {
        "vue-language-server" => "@vue/language-server",
        "astro-language-server" => "@astrojs/language-server",
        "dockerfile-ls" => "dockerfile-language-server-nodejs",
        "typescript" => "typescript-language-server",
        _ => id,
    }
}
pub fn executable(path: &Path) -> bool {
    if !path.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        path.metadata()
            .is_ok_and(|m| m.permissions().mode() & 0o111 != 0)
    }
    #[cfg(not(unix))]
    {
        true
    }
}
fn probe(base: PathBuf) -> Option<PathBuf> {
    let suffixes: &[&str] = if cfg!(windows) {
        &[".cmd", ".exe", ".bat", ""]
    } else {
        &[""]
    };
    suffixes.iter().find_map(|suffix| {
        let mut p = base.clone();
        p.as_mut_os_string().push(*suffix);
        executable(&p).then_some(p)
    })
}
pub fn which(name: &str) -> Option<PathBuf> {
    if Path::new(name).is_absolute() {
        return probe(name.into());
    }
    if name.is_empty() || Path::new(name).components().count() != 1 {
        return None;
    }
    let path = env::var_os("PATH")?;
    env::split_paths(&path)
        .filter(|p| p.is_absolute())
        .find_map(|d| probe(d.join(name)))
}
pub fn existing_binary(home: &Path, name: &str) -> Option<PathBuf> {
    if !home.is_absolute()
        || !matches!(
            Path::new(name).components().next(),
            Some(std::path::Component::Normal(_))
        )
        || Path::new(name).components().count() != 1
    {
        return None;
    }
    probe(home.join("lsp/bin").join(name))
        .or_else(|| probe(home.join("lsp/node_modules/.bin").join(name)))
        .or_else(|| which(name))
}
pub fn detect_status(home: &Path, id: &str) -> &'static str {
    let pkg = recipe_pkg_for(id);
    let r = INSTALL_RECIPES.iter().find(|r| r.0 == pkg);
    if existing_binary(home, r.map_or(pkg, |r| r.3)).is_some() {
        "installed"
    } else if r.is_some_and(|r| r.1 == "manual") {
        "manual-only"
    } else {
        "missing"
    }
}
pub fn install_plan(home: &Path, id: &str, manager: &str) -> Option<Value> {
    if !home.is_absolute() {
        return None;
    }
    let pkg = recipe_pkg_for(id);
    let &(_, strategy, version, bin, sdk) = INSTALL_RECIPES.iter().find(|r| r.0 == pkg)?;
    if let Some(path) = existing_binary(home, bin) {
        return Some(json!({"installed":path}));
    }
    let dir = home.join("lsp");
    let dest = dir.join("bin");
    match strategy {
        "manual" => Some(json!({"manual":bin})),
        "go" => Some(
            json!({"argv":["go","install",version],"env":{"GOBIN":dest},"timeout":600,"binary":bin}),
        ),
        "pip" => Some(
            json!({"python_tool":format!("lsp-{bin}"),"packages":[version],"binary":bin,"timeout":300}),
        ),
        "npm" => {
            let mut args = match manager.trim().to_ascii_lowercase().as_str() {
                "" | "npm" => json!([
                    "npm",
                    "install",
                    "--prefix",
                    dir,
                    "--silent",
                    "--no-fund",
                    "--no-audit"
                ]),
                "pnpm" => json!(["pnpm", "add", "--dir", dir]),
                "yarn" => json!(["yarn", "--cwd", dir, "add"]),
                _ => return None,
            };
            args.as_array_mut()?.push(json!(version));
            if sdk {
                args.as_array_mut()?.push(json!(TYPESCRIPT_SDK_PKG));
            }
            Some(
                json!({"argv":args,"timeout":300,"target":dir.join("node_modules/.bin").join(bin),
                "bin_dir":dest,"link_if_missing":!cfg!(windows)}),
            )
        }
        _ => None,
    }
}

crate::hermes_cli::config::readers! {
    LspCfg {
        package_manager,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    LspCfg {
        package_manager || "npm",
    }
}

crate::native::inputs::normalized! {
    LspCfg {
        package_manager_strip_lower ["package_manager"] trim_lower true true => "npm",
    }
}
