//! Profile-local inventory. Discovery reads metadata only and never loads a skill.
use super::{
    skills_config::{self, Names},
    subcommands::{_shared::Parsed, skills as arguments},
};
use crate::{
    amateras_constants::get_amateras_home,
    utils::files::{atomic_write, WriteOptions},
};
use serde_json::{json, Value};
use std::{
    fs,
    io::{self, IsTerminal, Write},
    path::Path,
};

type Output = Result<String, (i32, String)>;

fn error(e: io::Error) -> (i32, String) {
    (1, format!("Local skill access failed: {}", e.kind()))
}

fn plain(s: &str) -> String {
    s.chars()
        .filter(|c| {
            !c.is_control() && !matches!(*c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
        })
        .take(1024)
        .collect()
}

pub fn read_frontmatter(text: &str) -> Value {
    let mut lines = text.trim_start_matches('\u{feff}').lines();
    if lines.next().map(str::trim_end) != Some("---") {
        return json!({});
    }
    let mut result = json!({});
    for line in lines {
        if line.trim_end() == "---" {
            return result;
        }
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        if matches!(key, "name" | "description" | "category" | "version") {
            result[key] = json!(plain(value.trim().trim_matches(['\'', '"'])));
        }
    }
    json!({})
}

fn inventory(root: &Path, disabled: &Names) -> io::Result<Vec<Value>> {
    if root.is_symlink() {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    if !root.try_exists()? {
        return Ok(vec![]);
    }
    let root = root.canonicalize()?;
    let mut todo = vec![root.clone()];
    let mut out = vec![];
    let mut count = 0usize;
    while let Some(dir) = todo.pop() {
        if dir.canonicalize()? != dir {
            continue;
        }
        for item in fs::read_dir(&dir)? {
            count += 1;
            if count > 50000 {
                return Err(io::Error::other("skill inventory too large"));
            }
            let item = item?;
            let path = item.path();
            let kind = item.file_type()?;
            if kind.is_symlink() || item.file_name().to_string_lossy().starts_with('.') {
                continue;
            }
            if kind.is_dir() {
                todo.push(path);
                continue;
            }
            if !kind.is_file()
                || item.file_name() != "SKILL.md"
                || dir == root
                || item.metadata()?.len() > 1_048_576
            {
                continue;
            }
            if path.canonicalize()? != path {
                continue;
            }
            let Ok(raw) = fs::read_to_string(path) else {
                continue;
            };
            let meta = read_frontmatter(&raw);
            let Some(rel) = dir.strip_prefix(&root).ok().and_then(Path::to_str) else {
                continue;
            };
            let id = rel.replace('\\', "/");
            if id.chars().any(char::is_control) {
                continue;
            }
            let (category, name) = id.rsplit_once('/').unwrap_or(("", &id));
            let name = meta["name"]
                .as_str()
                .filter(|s| !s.is_empty())
                .unwrap_or(name);
            out.push(
                json!({"name":name,"identifier":id,"source":"local","trust_level":"local",
                "category":category,"description":meta["description"].as_str().unwrap_or_default(),
                "enabled":!disabled.contains(name) && !disabled.contains(&id)}),
            );
        }
    }
    out.sort_by(|a, b| {
        let order = |key: &str| a[key].as_str().cmp(&b[key].as_str());
        order("category")
            .then_with(|| order("name"))
            .then_with(|| order("identifier"))
    });
    Ok(out)
}

fn format_rows(rows: &[Value]) -> String {
    if rows.is_empty() {
        return "No matching local skills.".into();
    }
    let mut lines = vec![format!("Installed local skills ({})", rows.len())];
    for r in rows {
        let status = if r["enabled"] == true {
            "enabled"
        } else {
            "disabled"
        };
        lines.push(format!(
            "{}  [{}]  {}  {}",
            r["name"].as_str().unwrap_or_default(),
            status,
            plain(r["identifier"].as_str().unwrap_or_default()),
            r["description"].as_str().unwrap_or_default()
        ));
    }
    lines.join("\n")
}

fn configure(path: &Path, original: &str, config: &Value, rows: &[Value]) -> Output {
    let disabled = skills_config::get_disabled_skills(config, None, &Names::new());
    let summary = format!(
        "Global disabled skills: {}",
        disabled.into_iter().collect::<Vec<_>>().join(", ")
    );
    if !io::stdin().is_terminal() || rows.is_empty() {
        return Ok(summary);
    }
    if !original.trim().is_empty()
        && !serde_json::from_str::<Value>(original.trim_start_matches('\u{feff}'))
            .is_ok_and(|v| v.is_object())
    {
        return Ok(format!(
            "{summary}\nRead-only view. Editing requires a JSON-compatible configuration."
        ));
    }
    let ask = |prompt: &str| -> Output {
        eprint!("{prompt}");
        let mut s = String::new();
        if io::stdin().read_line(&mut s).map_err(error)? == 0 {
            return Err((1, "Cancelled.".into()));
        }
        Ok(s.trim().into())
    };
    eprintln!("{summary}\n{}", format_rows(rows));
    let scope = ask("Scope [global, slack, a2a, teams, google_chat, line]: ")?;
    let platform = match scope.as_str() {
        "" | "global" => None,
        s if skills_config::platforms().any(|p| p == s) => Some(s),
        _ => return Err((2, "Unknown platform.".into())),
    };
    let mut next = match platform {
        Some(p) => skills_config::normalize_skill_names(&config["skills"]["platform_disabled"][p]),
        None => skills_config::get_disabled_skills(config, None, &Names::new()),
    };
    let choice = ask("Toggle local skill names separated by commas (empty cancels): ")?;
    if choice.is_empty() {
        return Ok("Cancelled.".into());
    }
    let names: Names = choice.split(',').map(|s| s.trim().to_owned()).collect();
    for name in names {
        if rows.iter().filter(|v| v["name"] == name).count() != 1 {
            return Err((2, "Unknown or ambiguous skill.".into()));
        }
        if !next.remove(&name) {
            next.insert(name);
        }
    }
    let mut edited = config.clone();
    skills_config::save_disabled_skills(&mut edited, &next, platform, &Names::new())
        .map_err(|s| (1, s.into()))?;
    eprintln!("Disabled in this scope: {}", json!(next));
    if ask("Save changes? [y/N] ")? != "y" {
        return Ok("Cancelled.".into());
    }
    let unchanged = || -> io::Result<()> {
        if path.is_symlink() {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        match fs::read_to_string(path) {
            Ok(s) if s == original => Ok(()),
            Err(e) if e.kind() == io::ErrorKind::NotFound && original.is_empty() => Ok(()),
            _ => Err(io::Error::other("configuration changed")),
        }
    };
    unchanged().map_err(error)?;
    let options = WriteOptions {
        before_replace: Some(&unchanged),
        mode: Some(0o600),
        ..Default::default()
    };
    atomic_write(path, &options, |file| {
        serde_json::to_writer_pretty(&mut *file, &edited)?;
        writeln!(file)
    })
    .map_err(error)?;
    Ok("Saved local skill selection.".into())
}

fn run_at(home: &Path, args: &Value) -> Output {
    let action = args["skills_action"].as_str().unwrap_or_default();
    if action.is_empty() {
        return Ok("Usage: amateras skills {list|search|browse|inspect|config}".into());
    }
    if !matches!(action, "list" | "search" | "browse" | "inspect" | "config")
        || !matches!(args["source"].as_str().unwrap_or("all"), "all" | "local")
    {
        return Err((
            2,
            "Only local skill discovery and configuration are available.".into(),
        ));
    }
    if !home.is_absolute() || home.is_symlink() {
        return Err((1, "Invalid profile directory.".into()));
    }
    let path = home.join("config.yaml");
    if path.is_symlink() {
        return Err((1, "Refusing linked configuration.".into()));
    }
    let raw = match fs::read_to_string(&path) {
        Ok(s) => s,
        Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(error(e)),
    };
    let cfg = skills_config::read_selection(&raw).map_err(|s| (1, s.into()))?;
    let disabled = skills_config::get_disabled_skills(&cfg, None, &Names::new());
    let mut rows = inventory(&home.join("skills"), &disabled).map_err(error)?;
    match action {
        "config" => return configure(&path, &raw, &cfg, &rows),
        "inspect" => {
            let target = &args["identifier"];
            rows.retain(|r| &r["identifier"] == target || &r["name"] == target);
            if rows.len() != 1 {
                return Err((1, "Local skill missing or ambiguous.".into()));
            }
        }
        "list" if args["enabled_only"] == true => rows.retain(|r| r["enabled"] == true),
        "search" => {
            let query = args["query"].as_str().unwrap_or_default().to_lowercase();
            rows.retain(|r| {
                ["name", "identifier", "description"].iter().any(|k| {
                    r[*k]
                        .as_str()
                        .unwrap_or_default()
                        .to_lowercase()
                        .contains(&query)
                })
            });
            let n = args["limit"]
                .as_u64()
                .filter(|n| *n > 0)
                .ok_or_else(|| (2, "Invalid limit.".into()))?;
            rows.truncate(n.min(50000) as usize);
            if args["json"] == true {
                return serde_json::to_string_pretty(&rows).map_err(|e| (1, e.to_string()));
            }
        }
        "browse" => {
            let positive = |k: &str| {
                args[k]
                    .as_u64()
                    .filter(|v| *v > 0)
                    .ok_or_else(|| (2, "Expected positive page and size.".into()))
            };
            let size = positive("size")?;
            let offset = (positive("page")? - 1).saturating_mul(size);
            rows = rows
                .into_iter()
                .skip(offset.min(50000) as usize)
                .take(size.min(50000) as usize)
                .collect();
        }
        _ => {}
    }
    Ok(format_rows(&rows))
}

pub fn run(words: &[&str]) -> Output {
    let mut argv = vec!["skills"];
    argv.extend_from_slice(words);
    match arguments::parse(&argv).map_err(|e| (2, e))? {
        Parsed::Help(s) => Ok(s),
        Parsed::Args(v) => run_at(&get_amateras_home().map_err(|e| (1, e))?, &v),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_search_obeys_profile_and_disabled_filter() {
        let dir =
            std::env::temp_dir().join(format!("amateras-local-skills-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let root = dir.join("skills/docs/demo");
        fs::create_dir_all(&root).unwrap();
        fs::write(
            root.join("SKILL.md"),
            "---\nname: demo\ndescription: Local example\n---\nprivate body",
        )
        .unwrap();
        fs::write(dir.join("config.yaml"), "skills:\n  disabled: [demo]\n").unwrap();
        let Parsed::Args(a) = arguments::parse(&["skills", "search", "example", "--json"]).unwrap()
        else {
            panic!()
        };
        let output = run_at(&dir, &a).unwrap();
        assert!(output.contains("docs/demo") && !output.contains("private body"));
        let list = run_at(&dir, &json!({"skills_action":"list","enabled_only":true})).unwrap();
        assert!(list.contains("No matching"));
        assert!(run_at(&dir, &json!({"skills_action":"install"})).is_err());
        fs::remove_dir_all(dir).unwrap();
    }
}
