//! Static SDK admission. The host supplies syntax facts from its parser without loading code.
use super::{manifest::manifest, runtime};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Component, Path, PathBuf},
};

pub fn sdk_applicable(directory: &Path) -> bool {
    manifest(directory).is_ok()
}

pub type Surface = BTreeMap<String, BTreeSet<String>>;

pub fn sdk_exports(explicit: Option<&[String]>, declarations: &[String]) -> BTreeSet<String> {
    explicit
        .unwrap_or(declarations)
        .iter()
        .filter(|s| explicit.is_some() || !s.starts_with('_'))
        .cloned()
        .collect()
}

pub fn sdk_surface(mut modules: Surface) -> Surface {
    let names: Vec<_> = modules.keys().cloned().collect();
    for name in names {
        if let Some((parent, item)) = name.rsplit_once('.') {
            if let Some(exports) = modules.get_mut(parent) {
                exports.insert(item.into());
            }
        }
    }
    modules
}

/// Assignments are supplied in source order, after destructuring by the parser.
pub enum Binding {
    Constructor(String),
    Construct {
        target: String,
        callee: String,
    },
    Alias {
        target: String,
        source: String,
    },
    Relative {
        target: String,
        path: PathBuf,
        source: String,
    },
    Other(String),
}

pub struct Import {
    pub line: usize,
    pub module: String,
    pub name: String,
}

#[derive(Default)]
pub struct Source {
    pub bindings: Vec<Binding>,
    pub imports: Vec<Import>,
    pub private_attributes: Vec<String>,
    pub legacy_register: Option<usize>,
    pub register_referenced: bool,
}

pub struct Package {
    pub entry: PathBuf,
    pub files: BTreeMap<PathBuf, Source>,
}

fn relative(path: &Path) -> bool {
    !path.as_os_str().is_empty()
        && path
            .components()
            .all(|c| matches!(c, Component::Normal(s) if !s.to_string_lossy().starts_with('.')))
}

fn exports(
    package: &Package,
    path: &Path,
    symbol: &str,
    seen: &mut BTreeSet<PathBuf>,
    remaining: &mut usize,
) -> bool {
    if seen.len() >= 64 || !relative(path) || !seen.insert(path.to_owned()) {
        return false;
    }
    let mut constructors = BTreeSet::new();
    let mut declarations = BTreeSet::new();
    if let Some(source) = package.files.get(path) {
        for binding in &source.bindings {
            if *remaining == 0 {
                seen.remove(path);
                return false;
            }
            *remaining -= 1;
            let (name, is_plugin) = match binding {
                Binding::Constructor(name) => {
                    constructors.insert(name.as_str());
                    continue;
                }
                Binding::Construct { target, callee } => {
                    (target, constructors.contains(callee.as_str()))
                }
                Binding::Alias { target, source } => {
                    (target, declarations.contains(source.as_str()))
                }
                Binding::Relative {
                    target,
                    path,
                    source,
                } => (target, exports(package, path, source, seen, remaining)),
                Binding::Other(name) => (name, false),
            };
            constructors.remove(name.as_str());
            if is_plugin {
                declarations.insert(name.as_str());
            } else {
                declarations.remove(name.as_str());
            }
        }
    }
    seen.remove(path);
    declarations.contains(symbol)
}

fn legacy(source: &Source) -> Option<usize> {
    source
        .legacy_register
        .filter(|_| !source.register_referenced)
}

pub fn declares_sdk(package: &Package) -> bool {
    package
        .files
        .get(&package.entry)
        .is_some_and(|s| legacy(s).is_none())
        && exports(
            package,
            &package.entry,
            "plugin",
            &mut BTreeSet::new(),
            &mut 100_000,
        )
}

pub fn sdk_issues(package: &Package, surface: &Surface, core: &BTreeSet<String>) -> Vec<String> {
    let Some(entry) = package.files.get(&package.entry) else {
        return vec!["missing plugin entry".into()];
    };
    let mut issues = Vec::new();
    if !exports(
        package,
        &package.entry,
        "plugin",
        &mut BTreeSet::new(),
        &mut 100_000,
    ) {
        issues.push(format!(
            "{}:1 missing SDK plugin declaration",
            package.entry.display()
        ));
    } else if let Some(line) = legacy(entry) {
        issues.push(format!(
            "{}:{line} legacy register overrides the SDK declaration",
            package.entry.display()
        ));
    }
    let dashboard = Path::new("dashboard/plugin_api.py");
    let standalone = !package.files.iter().any(|(path, source)| {
        path != dashboard
            && source.imports.iter().any(|i| {
                let module = i.module.trim_start_matches('.');
                module == "dashboard.plugin_api" || module == "dashboard" && i.name == "plugin_api"
            })
    });
    let mut violations = BTreeSet::new();
    for (path, file) in &package.files {
        if !relative(path) {
            issues.push("invalid package path".into());
            continue;
        }
        if standalone && path == dashboard {
            continue;
        }
        for import in &file.imports {
            let module = import.module.as_str();
            let top = module.split('.').next().unwrap_or_default();
            if !core.contains(top)
                && !matches!(
                    top,
                    "hermes_sdk" | "hermes_plugins" | "amateras_sdk" | "amateras_plugins"
                )
            {
                continue;
            }
            let allowed = matches!(top, "hermes_sdk" | "amateras_sdk")
                && surface.get(module).is_some_and(|names| {
                    import.name.is_empty() || import.name == "*" || names.contains(&import.name)
                });
            if !allowed {
                let target = if import.name.is_empty() {
                    module.into()
                } else {
                    format!("{module}.{}", import.name)
                };
                violations.insert((path, import.line, target));
            }
        }
        for site in &file.private_attributes {
            issues.push(format!("private SDK attribute: {site}"));
        }
    }
    for (path, line, target) in violations {
        issues.push(format!(
            "{}:{line} {target}: only public SDK imports are allowed",
            path.display()
        ));
    }
    issues
}

pub fn admit<'a>(
    package: &Package,
    module: &'a runtime::Module,
    surface: &Surface,
    core: &BTreeSet<String>,
) -> Result<&'a runtime::Declaration, &'static str> {
    if !sdk_issues(package, surface, core).is_empty() {
        return Err("SDK admission refused");
    }
    runtime::declaration(module).ok_or("SDK declaration unavailable")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reexports_and_overrides() {
        let mut package = Package {
            entry: "__init__.py".into(),
            files: BTreeMap::new(),
        };
        let mut child = Source::default();
        child.bindings.push(Binding::Constructor("P".into()));
        child.bindings.push(Binding::Construct {
            target: "decl".into(),
            callee: "P".into(),
        });
        package.files.insert("child.py".into(), child);
        let mut entry = Source::default();
        entry.bindings.push(Binding::Relative {
            target: "plugin".into(),
            path: "child.py".into(),
            source: "decl".into(),
        });
        package.files.insert(package.entry.clone(), entry);
        assert!(declares_sdk(&package));
        package
            .files
            .get_mut(&package.entry)
            .unwrap()
            .legacy_register = Some(5);
        assert!(!declares_sdk(&package));
        assert!(!sdk_issues(&package, &Surface::new(), &BTreeSet::new()).is_empty());
    }
}
