//! Static verification recipes. Detection returns command descriptions only.
//! Upstream credits superagent-ai/grok-cli src/verify/recipes.ts (MIT).
use serde_json::{json, Value};
use std::{collections::BTreeSet, fs, path::Path};

fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

fn strings(v: &Value) -> Vec<&str> {
    let values = v
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_else(|| std::slice::from_ref(v));
    values
        .iter()
        .filter_map(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect()
}

pub fn normalize_recipe(raw: &Value) -> Option<Value> {
    let obj = raw.as_object()?;
    let pick = |key: &str, alias: &str| {
        obj.get(key)
            .filter(|v| truthy(v))
            .or_else(|| obj.get(alias))
            .unwrap_or(&Value::Null)
    };
    let name = pick("name", "appLabel").as_str()?.trim();
    if name.is_empty() {
        return None;
    }
    let kind = pick("kind", "appKind")
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("unknown");
    let start = pick("start", "startCommand")
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let port = match pick("port", "startPort") {
        Value::String(s) if s.trim().bytes().all(|c| c.is_ascii_digit()) => {
            s.trim().parse::<u16>().ok()
        }
        Value::Number(n) => n.as_u64().and_then(|v| u16::try_from(v).ok()),
        _ => None,
    }
    .filter(|n| *n != 0);
    let readiness = pick("readinessPath", "readiness_path")
        .as_str()
        .filter(|s| s.starts_with('/'))
        .unwrap_or("/");
    Some(json!({
        "name":name,"kind":kind,"start":start,"port":port,"readinessPath":readiness,
        "bootstrap":strings(pick("bootstrap", "installCommands")),
        "build":strings(pick("build","buildCommands")),
        "test":strings(pick("test","testCommands")),"evidence":strings(&raw["evidence"])
    }))
}

fn read_text(root: &Path, name: &str) -> Option<String> {
    let path = root.join(name);
    if !path.symlink_metadata().ok()?.is_file() {
        return None;
    }
    let mut text = fs::read_to_string(path).ok()?;
    if text.starts_with('\u{feff}') {
        text.remove(0);
    }
    Some(text)
}

fn first_existing<'a>(root: &Path, names: &[&'a str]) -> Option<&'a str> {
    names.iter().copied().find(|name| root.join(name).exists())
}

pub fn detect_package_manager(root: &Path) -> Option<&'static str> {
    [
        ("pnpm-lock.yaml", "pnpm"),
        ("bun.lock", "bun"),
        ("bun.lockb", "bun"),
        ("yarn.lock", "yarn"),
        ("package-lock.json", "npm"),
        ("uv.lock", "uv"),
        ("poetry.lock", "poetry"),
        ("Pipfile.lock", "pipenv"),
    ]
    .into_iter()
    .find_map(|(file, manager)| root.join(file).exists().then_some(manager))
}

fn infer_port_from_command(command: &str) -> Option<u32> {
    let digits = |s: &str| s.bytes().take(5).take_while(u8::is_ascii_digit).count();
    let word = |c: char| c == '_' || c.is_alphanumeric();
    for (index, _) in command.match_indices('-') {
        let tail = &command[index..];
        let Some(value) = tail
            .strip_prefix("--port")
            .or_else(|| tail.strip_prefix("-p"))
        else {
            continue;
        };
        if !value.starts_with(char::is_whitespace) {
            continue;
        }
        let value = value.trim_start();
        let n = digits(value);
        if n >= 2 {
            return value[..n].parse().ok();
        }
    }
    for (index, _) in command.match_indices("PORT=") {
        if command[..index].chars().next_back().is_some_and(word) {
            continue;
        }
        let value = &command[index + 5..];
        let n = digits(value);
        if n >= 2 && !value[n..].chars().next().is_some_and(word) {
            return value[..n].parse().ok();
        }
    }
    None
}

/// serde_json uses sorted object keys by default. Walk the validated document
/// once for the original order of script names in the evidence line.
fn script_names(raw: &str) -> Vec<String> {
    let bytes = raw.as_bytes();
    let mut names = Vec::new();
    let mut seen = BTreeSet::new();
    let (mut depth, mut i) = (0usize, 0usize);
    let mut scripts = false;
    while i < bytes.len() {
        match bytes[i] {
            b'{' | b'[' => depth += 1,
            b'}' | b']' => {
                depth = depth.saturating_sub(1);
                if depth < 2 {
                    scripts = false;
                }
            }
            b'"' => {
                let start = i;
                i += 1;
                while i < bytes.len() && bytes[i] != b'"' {
                    if bytes[i] == b'\\' {
                        i += 1;
                    }
                    i += 1;
                }
                if i >= bytes.len() {
                    break;
                }
                if depth <= 2 && raw[i + 1..].trim_start().starts_with(':') {
                    if let Ok(key) = serde_json::from_str::<String>(&raw[start..=i]) {
                        if depth == 1 {
                            scripts = key == "scripts";
                            if scripts {
                                names.clear();
                                seen.clear();
                            }
                        } else if depth == 2 && scripts && seen.insert(key.clone()) {
                            names.push(key);
                        }
                    }
                }
            }
            _ => {}
        }
        i += 1;
    }
    names
}

fn detect_node_recipe(root: &Path, pkg: &Value, raw: &str) -> Value {
    let manager = detect_package_manager(root);
    let scripts = &pkg["scripts"];
    let present = |name: &str| {
        pkg["dependencies"].get(name).is_some() || pkg["devDependencies"].get(name).is_some()
    };
    let (kind, label, default_port) = if present("next") {
        ("nextjs", "Next.js", Some(3000u32))
    } else if present("@sveltejs/kit") {
        ("sveltekit", "SvelteKit", Some(5173))
    } else if present("astro") {
        ("astro", "Astro", Some(4321))
    } else if present("@remix-run/dev") || present("@remix-run/react") {
        ("remix", "Remix", Some(3000))
    } else if present("react-scripts") {
        ("cra", "Create React App", Some(3000))
    } else if present("vite") {
        ("vite", "Vite", Some(5173))
    } else {
        ("node", "Node.js app", None)
    };
    let (prefix, install) = match manager {
        Some("pnpm") => ("pnpm", "pnpm install"),
        Some("bun") => ("bun run", "bun install"),
        Some("yarn") => ("yarn", "yarn install"),
        _ => ("npm run", "npm install"),
    };
    let runner = |name: &str| format!("{prefix} {name}");
    let runners = |names: &[&str]| -> Vec<String> {
        names
            .iter()
            .copied()
            .filter(|&n| truthy(&scripts[n]))
            .map(runner)
            .collect()
    };
    let start = ["dev", "start"].into_iter().find(|&s| truthy(&scripts[s]));
    let port = start.and_then(|n| {
        scripts[n]
            .as_str()
            .and_then(infer_port_from_command)
            .filter(|p| *p != 0)
            .or(default_port)
    });
    let mut evidence = vec!["Detected package.json".to_owned()];
    if let Some(pm) = manager {
        evidence.push(format!("Package manager: {pm}"));
    }
    let names = if scripts.is_object() {
        script_names(raw).join(", ")
    } else {
        String::new()
    };
    evidence.push(format!(
        "Scripts: {}",
        if names.is_empty() { "(none)" } else { &names }
    ));
    json!({"name":label,"kind":kind,"start":start.map(runner),"port":port,"readinessPath":"/",
        "bootstrap":[install],"build":runners(&["build","typecheck"]),"test":runners(&["test","check","lint"]),
        "evidence":evidence})
}

fn detect_python_recipe(root: &Path) -> Option<Value> {
    let pyproject = read_text(root, "pyproject.toml").unwrap_or_default();
    let requirements = read_text(root, "requirements.txt").unwrap_or_default();
    let manage = root.join("manage.py").exists();
    if pyproject.is_empty() && requirements.is_empty() && !manage && !root.join("setup.py").exists()
    {
        return None;
    }
    let lower = format!("{pyproject}\n{requirements}").to_lowercase();
    let install = match detect_package_manager(root) {
        Some("uv") => "uv sync",
        Some("poetry") => "poetry install",
        Some("pipenv") => "pipenv install",
        _ if !pyproject.is_empty() && requirements.is_empty() => "pip install -e .",
        _ => "pip install -r requirements.txt",
    };
    let mut tests = if root.join("tests").exists() {
        vec!["pytest"]
    } else {
        Vec::new()
    };
    let mut data = if manage || lower.contains("django") {
        let mut evidence = vec![if manage {
            "Detected manage.py"
        } else {
            "Detected Django dependency"
        }];
        if !pyproject.is_empty() {
            evidence.push("Detected pyproject.toml");
        }
        tests = vec!["python manage.py test"];
        json!({"name":"Django app","kind":"django","start":"python manage.py runserver 0.0.0.0:8000",
            "port":8000,"evidence":evidence})
    } else if lower.contains("fastapi") || lower.contains("uvicorn") {
        let module = first_existing(root, &["main.py", "app.py"])
            .unwrap_or("main.py")
            .trim_end_matches(".py");
        json!({"name":"FastAPI app","kind":"fastapi","start":format!("uvicorn {module}:app --host 0.0.0.0 --port 8000"),
            "port":8000,"evidence":["Detected Python project","Detected FastAPI/Uvicorn dependency"]})
    } else if lower.contains("flask") {
        let module = first_existing(root, &["app.py", "main.py"]).unwrap_or("app.py");
        json!({"name":"Flask app","kind":"flask","start":format!("flask --app {module} run --host 0.0.0.0 --port 5000"),
            "port":5000,"evidence":["Detected Python project","Detected Flask dependency"]})
    } else {
        if tests.is_empty() {
            tests.push("python -m unittest discover");
        }
        json!({"name":"Python project","kind":"python","evidence":["Detected Python project"]})
    };
    data["bootstrap"] = json!([install]);
    data["test"] = json!(tests);
    normalize_recipe(&data)
}

fn detect_make_recipe(root: &Path) -> Option<Value> {
    let text = read_text(root, "Makefile")?;
    let targets: Vec<_> = text
        .lines()
        .filter_map(|line| {
            let (target, tail) = line.split_once(':')?;
            (!target.is_empty()
                && target
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"_.-".contains(&c))
                && (tail.is_empty() || tail.starts_with(char::is_whitespace)))
            .then_some(target)
        })
        .collect();
    let pick = |names: &[&str]| {
        names
            .iter()
            .find(|s| targets.contains(*s))
            .map(|n| format!("make {n}"))
    };
    let labels = if targets.is_empty() {
        "(none)".into()
    } else {
        targets.join(", ")
    };
    normalize_recipe(&json!({
        "name":"Makefile-driven project","kind":"make","bootstrap":pick(&["install","setup","bootstrap"]),
        "build":pick(&["build","compile"]),"test":pick(&["test","check"]),"start":pick(&["run","start","serve","dev"]),
        "evidence":["Detected Makefile", format!("Targets: {labels}")]
    }))
}

pub fn detect_recipe(root: &Path) -> Option<Value> {
    if let Some(raw) = read_text(root, "package.json") {
        if let Ok(pkg @ Value::Object(_)) = serde_json::from_str::<Value>(&raw) {
            return Some(detect_node_recipe(root, &pkg, &raw));
        }
    }
    if let Some(python) = detect_python_recipe(root) {
        return Some(python);
    }
    for (file, label, kind, build, test, start, entry) in [
        (
            "go.mod",
            "Go project",
            "go",
            "go build ./...",
            "go test ./...",
            "go run .",
            "main.go",
        ),
        (
            "Cargo.toml",
            "Rust project",
            "rust",
            "cargo build",
            "cargo test",
            "cargo run",
            "src/main.rs",
        ),
    ] {
        if root.join(file).exists() {
            return normalize_recipe(&json!({"name":label,"kind":kind,"build":build,"test":test,
                "start":root.join(entry).exists().then_some(start),"evidence":[format!("Detected {file}")]}));
        }
    }
    if root.join("pom.xml").exists() {
        return normalize_recipe(
            &json!({"name":"Maven project","kind":"maven","build":"mvn package",
            "test":"mvn test","evidence":["Detected pom.xml"]}),
        );
    }
    if first_existing(root, &["build.gradle", "build.gradle.kts"]).is_some() {
        let runner = if root.join("gradlew").exists() {
            "./gradlew"
        } else {
            "gradle"
        };
        return normalize_recipe(
            &json!({"name":"Gradle project","kind":"gradle","build":format!("{runner} build"),
            "test":format!("{runner} test"),"evidence":["Detected Gradle build file"]}),
        );
    }
    if let Some(recipe) = detect_make_recipe(root) {
        return Some(recipe);
    }
    let compose = first_existing(
        root,
        &[
            "docker-compose.yml",
            "docker-compose.yaml",
            "compose.yml",
            "compose.yaml",
        ],
    )?;
    normalize_recipe(
        &json!({"name":"docker-compose project","kind":"compose","build":"docker compose build",
        "start":"docker compose up","evidence":[format!("Detected {compose}")]}),
    )
}

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    pub struct Recipe {
        name: String,
        kind: String => "unknown",
        bootstrap: Vec<String> => [],
        build: Vec<String> => [],
        test: Vec<String> => [],
        start: Option<String> => null,
        port: Option<i64> => null,
        readiness_path: String => "/",
        evidence: Vec<String> => [],
    }
}

pub fn lookup_script_runners(key: &str) -> Option<&'static str> {
    match key {
        "pnpm" => Some("pnpm {}"),
        "bun" => Some("bun run {}"),
        "yarn" => Some("yarn {}"),
        _ => None,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Raw {
        app_kind ["appKind"],
        app_label ["appLabel"],
        bootstrap,
        build,
        build_commands ["buildCommands"],
        evidence,
        install_commands ["installCommands"],
        kind,
        name,
        port,
        start,
        start_command ["startCommand"],
        start_port ["startPort"],
        test,
        test_commands ["testCommands"],
    }
}

crate::native::inputs::required! {
    Picked {
        bootstrap,
        build,
        start,
        test,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Lower {
        django ["django"],
        fastapi ["fastapi"],
        flask ["flask"],
        uvicorn ["uvicorn"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Raw {
        bootstrap_or_installcommands ["bootstrap", "installCommands"],
        build_or_buildcommands ["build", "buildCommands"],
        kind_or_appkind ["kind", "appKind"],
        name_or_applabel ["name", "appLabel"],
        port_or_startport ["port", "startPort"],
        readinesspath_or_readiness_path ["readinessPath", "readiness_path"],
        start_or_startcommand ["start", "startCommand"],
        test_or_testcommands ["test", "testCommands"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Pkg {
        dependencies,
        dev_dependencies ["devDependencies"],
        scripts,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(test: impl FnOnce(&Path)) {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let next = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        struct Temp(std::path::PathBuf);
        impl Drop for Temp {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "amateras-recipe-{}-{stamp}-{next}",
            std::process::id()
        ));
        fs::create_dir(&root).unwrap();
        let temp = Temp(root);
        test(&temp.0);
    }

    #[test]
    fn tolerant_loader_and_aliases() {
        let raw = json!({"appLabel":" demo ","appKind":" site ","startCommand":" launch ",
            "installCommands":["  a ",null,1,""],"testCommands":"test","readiness_path":"/ready",
            "startPort":" 65535 ","build":[],"buildCommands":["a","a"]});
        let normalized = normalize_recipe(&raw).unwrap();
        assert_eq!(
            normalized,
            json!({"name":"demo","kind":"site","start":"launch","bootstrap":["a"],
            "test":["test"],"build":["a","a"],"readinessPath":"/ready","evidence":[],"port":65535})
        );
        assert_eq!(normalize_recipe(&normalized), Some(normalized));
        assert!(normalize_recipe(&json!({"name":"  "})).is_none());
        assert!(normalize_recipe(&Value::Null).is_none());
    }

    #[test]
    fn port_bounds_and_start_flag_priority() {
        for port in [
            json!(0),
            json!(-1),
            json!("65536"),
            json!("+80"),
            json!(80.5),
        ] {
            let p =
                normalize_recipe(&json!({"name":"x","port":port,"readinessPath":"ready"})).unwrap();
            assert!(p["port"].is_null());
            assert_eq!(p["readinessPath"], "/");
        }
        assert_eq!(
            infer_port_from_command("PORT=5000 dev --port 3100"),
            Some(3100)
        );
        assert_eq!(infer_port_from_command("serve -p 81"), Some(81));
        assert_eq!(infer_port_from_command("REPORT=8080 PORT=33xy"), None);
        assert_eq!(infer_port_from_command("PORT=4567 run"), Some(4567));
        assert_eq!(infer_port_from_command("run --port=1234"), None);
    }

    #[test]
    fn node_priority_manager_and_evidence_order() {
        project(|dir| {
            for f in ["pyproject.toml", "yarn.lock", "bun.lockb", "pnpm-lock.yaml"] {
                fs::write(dir.join(f), "django").unwrap();
            }
            fs::write(dir.join("package.json"), concat!("\u{feff}", r#"{
                "dependencies":{"vite":"1"},"devDependencies":{"next":"1"},
                "scripts":{"test":"t","start":"s","dev":"next dev -p 3020","build":"b","lint":"l","typecheck":"c"}
            }"#)).unwrap();
            let r = detect_recipe(dir).unwrap();
            assert_eq!(r["kind"], "nextjs");
            assert_eq!(r["start"], "pnpm dev");
            assert_eq!(r["port"], 3020);
            assert_eq!(r["test"], json!(["pnpm test", "pnpm lint"]));
            assert_eq!(r["build"], json!(["pnpm build", "pnpm typecheck"]));
            assert_eq!(
                r["evidence"][2],
                "Scripts: test, start, dev, build, lint, typecheck"
            );
        });
    }

    #[test]
    fn python_precedence_and_malformed_node_fallback() {
        project(|dir| {
            fs::write(dir.join("package.json"), "{").unwrap();
            fs::write(dir.join("requirements.txt"), "Flask\nUvicorn").unwrap();
            fs::write(dir.join("uv.lock"), "").unwrap();
            fs::write(dir.join("app.py"), "").unwrap();
            let r = detect_recipe(dir).unwrap();
            assert_eq!(r["bootstrap"], json!(["uv sync"]));
            assert_eq!(r["start"], "uvicorn app:app --host 0.0.0.0 --port 8000");
            fs::write(dir.join("manage.py"), "").unwrap();
            assert_eq!(detect_recipe(dir).unwrap()["kind"], "django");
        });
    }

    #[test]
    fn manifest_precedence_and_make_target_selection() {
        project(|dir| {
            assert!(detect_recipe(dir).is_none());
            fs::write(dir.join("compose.yaml"), "").unwrap();
            assert_eq!(detect_recipe(dir).unwrap()["kind"], "compose");
            fs::write(
                dir.join("Makefile"),
                " test:\nrun::\nserve:\ncheck: x\nsetup:\ninstall:\n",
            )
            .unwrap();
            let r = detect_recipe(dir).unwrap();
            assert_eq!(r["bootstrap"], json!(["make install"]));
            assert_eq!(r["start"], "make serve");
            assert_eq!(r["test"], json!(["make check"]));
            for (file, kind) in [
                ("build.gradle.kts", "gradle"),
                ("pom.xml", "maven"),
                ("Cargo.toml", "rust"),
                ("go.mod", "go"),
            ] {
                fs::write(dir.join(file), "").unwrap();
                assert_eq!(detect_recipe(dir).unwrap()["kind"], kind);
            }
            assert!(detect_recipe(dir).unwrap()["start"].is_null());
            fs::write(dir.join("main.go"), "").unwrap();
            assert_eq!(detect_recipe(dir).unwrap()["start"], "go run .");
        });
    }
}
