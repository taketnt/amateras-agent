//! Local skill bundle commands.
use super::subcommands::{_shared::Parsed, bundles as arguments};
use crate::{
    agent::skill_bundles::{delete_bundle, reload_bundles, save_bundle, scan_bundles, slugify},
    amateras_constants::get_amateras_home,
};
use serde_json::Value;
use std::{
    io::{self, IsTerminal},
    path::{Path, PathBuf},
};

type Output = Result<String, (i32, String)>;

fn text(value: &str) -> String {
    value
        .chars()
        .filter(|c| !c.is_control() || *c == '\n')
        .collect()
}

fn failure(e: io::Error) -> (i32, String) {
    if e.kind() == io::ErrorKind::AlreadyExists {
        (1, "Bundle exists. Pass --force to overwrite.".into())
    } else {
        (1, format!("Bundle operation failed: {}", e.kind()))
    }
}

fn command(dir: &Path, args: &Value) -> Output {
    if !dir.is_absolute() || dir.is_symlink() {
        return Err((1, "Invalid local bundle directory.".into()));
    }
    let rows = scan_bundles(dir).map_err(failure)?;
    let action = args["bundles_action"].as_str().unwrap_or("list");
    let name = args["name"].as_str().unwrap_or_default().trim();
    let slug = slugify(name);
    if matches!(action, "create" | "delete" | "show")
        && (slug.is_empty() || name.contains(['/', '\\']) || name.chars().any(char::is_control))
    {
        return Err((2, "Invalid bundle name.".into()));
    }

    match action {
        "show" => {
            let row = rows
                .get(&slug)
                .ok_or_else(|| (1, "Bundle not found.".into()))?;
            let skills = row["skills"].as_array().unwrap();
            let mut lines = vec![
                format!("/{slug}  {}", row["name"].as_str().unwrap_or_default()),
                format!("  {}", row["description"].as_str().unwrap_or_default()),
                format!("  File: {}", row["path"].as_str().unwrap_or_default()),
                format!("  Skills ({}):", skills.len()),
            ];
            lines.extend(
                skills
                    .iter()
                    .filter_map(Value::as_str)
                    .map(|s| format!("    - {s}")),
            );
            if let Some(s) = row["instruction"].as_str().filter(|s| !s.is_empty()) {
                lines.push(format!("  Instruction:\n    {s}"));
            }
            Ok(text(&lines.join("\n")))
        }
        "create" => {
            let mut skills: Vec<_> = args["skill"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .collect();
            if skills.is_empty() && io::stdin().is_terminal() {
                loop {
                    eprint!("skill> ");
                    let mut line = String::new();
                    if io::stdin().read_line(&mut line).map_err(failure)? == 0 {
                        return Err((1, "Cancelled.".into()));
                    }
                    if line.trim().is_empty() {
                        break;
                    }
                    skills.push(line.trim().into());
                }
            }
            if skills.is_empty() {
                return Err((2, "At least one --skill is required.".into()));
            }
            let path = save_bundle(
                dir,
                name,
                &skills,
                args["description"].as_str().unwrap_or_default(),
                args["instruction"].as_str().unwrap_or_default(),
                args["force"] == true,
            )
            .map_err(failure)?;
            Ok(format!(
                "Created bundle: {}\n  Invoke with: /{slug} (loads {} skills)",
                path.display(),
                skills.len()
            ))
        }
        "delete" => {
            let path = delete_bundle(dir, name).map_err(failure)?;
            Ok(format!("Deleted bundle: {}", path.display()))
        }
        "reload" => {
            let diff = reload_bundles(dir, &rows).map_err(failure)?;
            Ok(format!(
                "Added {}, removed {}. {} bundle(s) loaded.",
                diff["added"].as_array().map_or(0, Vec::len),
                diff["removed"].as_array().map_or(0, Vec::len),
                diff["total"]
            ))
        }
        "list" => {
            let mut out = vec![format!("Skill Bundles ({})", rows.len())];
            for (key, row) in rows {
                out.push(format!(
                    "/{key}\t{}\t{}\t{}",
                    row["name"].as_str().unwrap_or_default(),
                    row["skills"].as_array().map_or(0, Vec::len),
                    row["description"].as_str().unwrap_or_default()
                ));
            }
            out.push(format!("Bundles directory: {}", dir.display()));
            Ok(out
                .join("\n")
                .chars()
                .filter(|c| !c.is_control() || matches!(*c, '\n' | '\t'))
                .collect())
        }
        _ => Err((2, "Unknown bundle command.".into())),
    }
}

pub fn run(words: &[&str]) -> Output {
    let mut argv = vec!["bundles"];
    argv.extend_from_slice(words);
    let args = match arguments::parse(&argv).map_err(|e| (2, e))? {
        Parsed::Help(s) => return Ok(s),
        Parsed::Args(v) => v,
    };
    let dir = match std::env::var_os("AMATERAS_BUNDLES_DIR").filter(|s| !s.is_empty()) {
        Some(s) => PathBuf::from(s),
        None => get_amateras_home()
            .map_err(|e| (1, e))?
            .join("skill-bundles"),
    };
    command(&dir, &args)
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        description => "",
    }
    Info {
        instruction,
        skills => [],
    }
}

crate::native::inputs::required! {
    Diff {
        added,
        removed,
        total,
    }
    Entry {
        name,
    }
    Info {
        description,
        instruction,
        name,
        path,
        skills,
        slug,
    }
}

crate::native::inputs::checks! {
    Info {
        has_description ["description"] truthy,
        has_instruction ["instruction"] truthy,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::fs;

    #[test]
    fn local_bundle_roundtrip() {
        let dir =
            std::env::temp_dir().join(format!("amateras-bundles-test-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let Parsed::Args(a) =
            arguments::parse(&["bundles", "create", "A_B", "-s", "one", "-s", "two"]).unwrap()
        else {
            panic!()
        };
        assert!(command(&dir, &a).unwrap().contains("/a-b"));
        assert!(command(&dir, &a).is_err());
        let show = json!({"bundles_action":"show","name":"a-b"});
        assert!(command(&dir, &show).unwrap().contains("Skills (2)"));
        command(&dir, &json!({"bundles_action":"delete","name":"a-b"})).unwrap();
        fs::remove_dir(dir).unwrap();
    }
}
