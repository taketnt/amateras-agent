//! Local skin CLI. No background watcher or network access.
use super::skin_engine::{configured_skin_name, document, list_skins, load_skin, valid_name};
use super::subcommands::{_shared::Parsed, skin};
use crate::utils::files::atomic_write_text;
use serde_json::{json, Value};
use std::{fs, io, path::Path, sync::Mutex};

fn read(path: &Path) -> Result<Option<String>, String> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() => fs::read_to_string(path)
            .map(Some)
            .map_err(|e| e.to_string()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.to_string()),
        _ => Err("expected regular file, refusing symlink or directory".into()),
    }
}

fn write(path: &Path, old: Option<&str>, new: &str) -> Result<(), String> {
    if read(path)?.as_deref() != old {
        return Err("file changed during skin edit".into());
    }
    atomic_write_text(path, new).map_err(|e| e.to_string())
}

fn edit(raw: &str, section: &str, key: &str, value: &str) -> Result<String, String> {
    let config = section == "display";
    let mut doc = document(raw, config)?;
    if !doc.data[section].is_null() && !doc.data[section].is_object() {
        return Err(format!("{section} must be a mapping"));
    }
    let encoded = Value::from(value);
    if doc.json {
        doc.data[section][key] = encoded;
        return serde_json::to_string_pretty(&doc.data).map_err(|e| e.to_string());
    }
    let newline = if raw.contains("\r\n") { "\r\n" } else { "\n" };
    let mut lines: Vec<_> = raw.lines().map(str::to_owned).collect();
    let row = doc.rows.get(&(section.into(), String::new())).copied();
    let field = doc.rows.get(&(section.into(), key.into())).copied();
    let indent = |i: usize| lines[i].len() - lines[i].trim_start_matches(' ').len();
    if let Some(i) = field {
        let spaces = indent(i);
        if lines[i + 1..]
            .iter()
            .find(|l| !l.trim().is_empty() && !l.trim_start().starts_with('#'))
            .is_some_and(|l| l.len() - l.trim_start().len() > spaces)
        {
            return Err("cannot replace nested field".into());
        }
        lines[i] = format!("{}{key}: {encoded}", " ".repeat(spaces));
    } else if let Some(i) = row {
        let tail = lines[i].split_once(':').unwrap().1.trim();
        if !tail.is_empty() && !tail.starts_with('#') {
            doc.data[section][key] = encoded;
            lines[i] = format!("{section}: {}", doc.data[section]);
        } else {
            let spaces = doc
                .rows
                .iter()
                .find(|((group, name), _)| group == section && !name.is_empty())
                .map(|(_, n)| indent(*n))
                .unwrap_or(2);
            lines.insert(i + 1, format!("{}{key}: {encoded}", " ".repeat(spaces)));
        }
    } else {
        lines.push(format!("{section}:"));
        lines.push(format!("  {key}: {encoded}"));
    }
    let result = lines.join(newline) + newline;
    if document(&result, config)?.data[section][key] != value {
        return Err("could not verify skin edit".into());
    }
    Ok(result)
}

fn execute(home: &Path, args: &Value) -> Result<String, String> {
    static EDIT: Mutex<()> = Mutex::new(());
    let _guard = EDIT.lock().map_err(|_| "skin lock unavailable")?;
    let config = home.join("config.yaml");
    let raw = read(&config)?;
    let source = raw.as_deref().unwrap_or("");
    let cfg = document(source, true)?.data;
    let active = configured_skin_name(&cfg);
    let activate = |name: &str| {
        let next = edit(source, "display", "skin", name)?;
        write(&config, raw.as_deref(), &next)
    };
    match args["skin_command"].as_str().unwrap_or("list") {
        "list" => Ok(list_skins(home)
            .into_iter()
            .map(|s| {
                let mark = if s["name"] == active { "*" } else { " " };
                let name = s["name"].as_str().unwrap_or("");
                let origin = s["source"].as_str().unwrap_or("");
                let description: String = s["description"]
                    .as_str()
                    .unwrap_or("")
                    .chars()
                    .filter(|c| !c.is_control())
                    .collect();
                format!("{mark} {name:<16} {origin:<8} {description}")
            })
            .collect::<Vec<_>>()
            .join("\n")),
        "use" => {
            let name = args["name"]
                .as_str()
                .filter(|s| valid_name(s))
                .ok_or("invalid skin name")?;
            activate(name)?;
            Ok(format!("✓ active skin → {name}"))
        }
        "set" => {
            let key = args["key"]
                .as_str()
                .filter(|k| valid_name(k))
                .ok_or("invalid color key")?;
            let value = args["value"].as_str().unwrap_or("");
            if value.len() != 7
                || !value.starts_with('#')
                || !value[1..].bytes().all(|b| b.is_ascii_hexdigit())
            {
                return Err("expected #rrggbb hex color".into());
            }
            let name = args["skin"].as_str().unwrap_or(active);
            let dir = home.join("skins");
            if !valid_name(name) || dir.is_symlink() {
                return Err("unsafe skin path".into());
            }
            let mut path = dir.join(format!("{name}.yaml"));
            let mut data = read(&path)?;
            let target = if data.is_some() {
                name.to_owned()
            } else {
                let target = format!("{name}-custom");
                if !valid_name(&target) {
                    return Err("skin name too long".into());
                }
                path = dir.join(format!("{target}.yaml"));
                data = read(&path)?;
                target
            };
            let next = if let Some(existing) = &data {
                let mut updated = edit(existing, "colors", key, value)?;
                if document(existing, false)?.data.get("name").is_none() {
                    let mut doc = document(&updated, false)?;
                    if doc.json {
                        doc.data["name"] = Value::from(target.as_str());
                        updated = doc.data.to_string();
                    } else {
                        updated.push_str(&format!("name: {}\n", Value::from(target.as_str())));
                    }
                }
                updated
            } else {
                let skin = load_skin(home, name);
                let mut copy = json!({
                    "name":target, "description":format!("{name} + custom {key}"),
                    "colors":skin["colors"], "branding":skin["branding"],
                    "tool_prefix":skin["tool_prefix"]
                });
                copy["colors"][key] = Value::from(value);
                serde_json::to_string_pretty(&copy).map_err(|e| e.to_string())?
            };
            if target != name {
                edit(source, "display", "skin", &target)?;
            }
            write(&path, data.as_deref(), &next)?;
            if target != name {
                activate(&target)?;
            }
            Ok(format!("✓ {key} = {value} in {}", path.display()))
        }
        _ => Err("unknown skin command".into()),
    }
}

pub fn run(words: &[&str]) -> Result<String, (i32, String)> {
    let mut argv = vec!["skin"];
    argv.extend_from_slice(words);
    match skin::parse(&argv).map_err(|e| (2, e))? {
        Parsed::Help(text) => Ok(text),
        Parsed::Args(args) => crate::amateras_constants::get_amateras_home()
            .and_then(|home| execute(&home, &args))
            .map_err(|e| (1, e)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_change_one_color() {
        let raw = "name: test\ncolors:\n  bg: '#555555'\n  tool: '#abcdef'\n# keep\n";
        let out = edit(raw, "colors", "tool", "#123456").unwrap();
        assert_eq!(out, raw.replace("'#abcdef'", "\"#123456\""));
        assert!(edit("display: bad\n", "display", "skin", "ares").is_err());
        assert!(!valid_name("../bad"));
    }

    #[test]
    fn fork_switch_and_preserve() {
        let id = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let home = std::env::temp_dir().join(format!("skin-{}-{id}", std::process::id()));
        fs::create_dir(&home).unwrap();
        let command = |words: &[&str]| {
            let Parsed::Args(args) = skin::parse(words).unwrap() else {
                panic!()
            };
            execute(&home, &args)
        };
        assert!(command(&["skin", "set", "tool", "bad"]).is_err());
        command(&["skin", "use", "mono"]).unwrap();
        command(&["skin", "set", "tool", "#aabbcc"]).unwrap();
        command(&["skin", "set", "ui_label", "#123456"]).unwrap();
        assert!(command(&["skin", "list"])
            .unwrap()
            .contains("* mono-custom"));
        let skin = load_skin(&home, "mono-custom");
        assert_eq!(skin["colors"]["tool"], "#aabbcc");
        assert_eq!(skin["colors"]["ui_label"], "#123456");
        fs::remove_dir_all(home).unwrap();
    }
}
