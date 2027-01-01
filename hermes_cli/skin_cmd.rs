//! Local skin CLI. No background watcher or network access.
use super::config_backend::{self, encode, parse, read_versioned, update_config};
use super::skin_engine::{configured_skin_name, list_skins, load_skin, valid_name};
use super::subcommands::{_shared::Parsed, skin};
use crate::utils::files::{atomic_write, WriteOptions};
use serde_json::{json, Value};
use std::{
    io::{self, Write},
    path::Path,
    sync::Mutex,
};

fn read(path: &Path) -> Result<Option<String>, String> {
    config_backend::snapshot(path)
        .map_err(|e| e.to_string())?
        .map(|b| String::from_utf8(b).map_err(|_| "invalid skin UTF-8".to_string()))
        .transpose()
}

fn write(path: &Path, old: Option<&str>, new: &str) -> Result<(), String> {
    let unchanged = || {
        if config_backend::snapshot(path)?.as_deref() != old.map(str::as_bytes) {
            return Err(io::Error::other("file changed during skin edit"));
        }
        Ok(())
    };
    let options = WriteOptions {
        before_replace: Some(&unchanged),
        create_mode: Some(0o600),
        fsync_dir: true,
        ..Default::default()
    };
    atomic_write(path, &options, |file| file.write_all(new.as_bytes())).map_err(|e| e.to_string())
}

fn edit(raw: &str, section: &str, key: &str, value: &str) -> Result<String, String> {
    let old = parse(raw)?;
    if !old[section].is_null() && !old[section].is_object() {
        return Err(format!("{section} must be a mapping"));
    }
    if old[section][key].is_object() || old[section][key].is_array() {
        return Err("cannot replace nested field".into());
    }
    let mut next = old.clone();
    next[section][key] = json!(value);
    encode(Some(raw.as_bytes()), &old, &next).map(|(text, _)| text)
}

fn execute(home: &Path, args: &Value) -> Result<String, String> {
    static EDIT: Mutex<()> = Mutex::new(());
    let _guard = EDIT.lock().map_err(|_| "skin lock unavailable")?;
    let (source, version) = read_versioned(home)?;
    let cfg = parse(&source)?;
    let active = configured_skin_name(&cfg);
    let activate = |name: &str| {
        update_config(home, version, |doc| {
            if !doc["display"].is_null() && !doc["display"].is_object() {
                return Err("invalid display section".into());
            }
            if !doc["display"]["skin"].is_null() && !doc["display"]["skin"].is_string() {
                return Err("invalid skin name".into());
            }
            doc["display"]["skin"] = json!(name);
            Ok(())
        })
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
                let old = parse(&updated)?;
                if old.get("name").is_none() {
                    let mut next = old.clone();
                    next["name"] = json!(target);
                    updated = encode(Some(updated.as_bytes()), &old, &next)?.0;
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
                edit(&source, "display", "skin", &target)?;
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

crate::native::patterns::compiled!(HEX_PATTERN, r#"^#[0-9a-fA-F]{6}$"#);

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        colors,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Display {
        skin || "default",
    }
}

crate::native::inputs::required! {
    Data {
        colors,
    }
}

crate::native::inputs::assign! {
    Data {
        set_colors ["colors"] => {},
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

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
