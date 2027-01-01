//! Secret removal for a private staging tree. Never publish on a scrub error.
use crate::utils::files::atomic_write_text;
use serde_json::Value;
use std::{fs, io, path::Path};

pub const GATEWAY_CONNECTION_STORES: [&str; 2] =
    ["gateway-connections.json", "gateway-connection-tokens.json"];

pub fn gateway_connection_store(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    [
        "gateway-connection.json",
        "gateway-connections.json",
        "gateway-connection-tokens.json",
        "gateway-connections-tokens.json",
    ]
    .iter()
    .any(|base| {
        lower
            .strip_prefix(*base)
            .is_some_and(|rest| rest.is_empty() || (rest.starts_with('.') && rest.len() > 1))
    })
}

pub fn should_redact_export_file(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|v| v.to_str()) else {
        return false;
    };
    let lower = name.to_ascii_lowercase();
    name == ".cursorrules"
        || lower.ends_with(".env.example")
        || lower.starts_with("config.yaml.")
        || Path::new(&lower)
            .extension()
            .and_then(|s| s.to_str())
            .is_some_and(|ext| {
                matches!(
                    ext,
                    "md" | "txt"
                        | "yaml"
                        | "yml"
                        | "json"
                        | "jsonl"
                        | "toml"
                        | "ini"
                        | "cfg"
                        | "conf"
                        | "py"
                        | "sh"
                        | "bash"
                        | "zsh"
                        | "js"
                        | "ts"
                        | "tsx"
                        | "jsx"
                        | "css"
                        | "html"
                        | "xml"
                        | "csv"
                )
            })
}

fn mask_node(node: &mut Value) -> bool {
    let mut changed = false;
    match node {
        Value::Array(items) => {
            for value in items {
                changed |= mask_node(value);
            }
        }
        Value::Object(fields) => {
            if fields.len() == 2 && fields.contains_key("encoding") {
                if let Some(Value::String(value)) = fields.get_mut("value") {
                    if !value.is_empty() && value != "***" {
                        *value = "***".to_owned();
                        return true;
                    }
                }
            }
            for value in fields.values_mut() {
                changed |= mask_node(value);
            }
        }
        _ => (),
    }
    changed
}

pub fn mask_secret_envelopes(text: &str) -> String {
    if let Ok(mut doc) = serde_json::from_str::<Value>(text) {
        if mask_node(&mut doc) {
            return serde_json::to_string_pretty(&doc).unwrap_or_else(|_| "{}".into());
        }
    }
    text.to_owned()
}

/// The caller supplies the local text redactor and must exclude machine-wide stores
/// during staging. The second argument forces redaction regardless of user settings.
pub fn scrub_export_secrets(
    staged: &Path,
    mut redact: impl FnMut(&str, bool) -> io::Result<String>,
) -> io::Result<()> {
    if !staged.symlink_metadata()?.is_dir() {
        return Err(io::Error::other("expected a private export directory"));
    }
    let mut pending = vec![staged.to_owned()];
    while let Some(dir) = pending.pop() {
        for item in fs::read_dir(dir)? {
            let item = item?;
            let path = item.path();
            let name = item.file_name();
            let name = name
                .to_str()
                .ok_or_else(|| io::Error::other("non-UTF8 export name"))?;
            if gateway_connection_store(name) || name.eq_ignore_ascii_case(".env") {
                return Err(io::Error::other("credential store in export staging tree"));
            }
            let kind = item.file_type()?;
            if kind.is_dir() {
                pending.push(path);
                continue;
            }
            if kind.is_symlink() {
                let target = path.canonicalize()?;
                if !target.starts_with(staged.canonicalize()?) || !target.is_file() {
                    return Err(io::Error::other("untrusted export link"));
                }
            } else if !kind.is_file() {
                return Err(io::Error::other("unsupported export file"));
            }
            if !should_redact_export_file(&path) {
                continue;
            }
            let source = fs::read_to_string(&path)?;
            let text = source.strip_prefix('\u{feff}').unwrap_or(&source);
            let lower = name.to_ascii_lowercase();
            let masked = if lower == "config.yaml" || lower.starts_with("config.yaml.") {
                // Config backups may have arbitrary suffixes. Resolve aliases
                // before redacting and never retain comments containing secrets.
                let doc = super::config_backend::parse_value(text).map_err(io::Error::other)?;
                if doc.is_object() {
                    serde_json::to_string_pretty(&super::config::safe_display(&doc))?
                } else if lower == "config.yaml" && !doc.is_null() {
                    return Err(io::Error::other("invalid export configuration"));
                } else {
                    mask_secret_envelopes(text)
                }
            } else {
                mask_secret_envelopes(text)
            };
            let redacted = redact(&masked, true)?;
            if redacted != text {
                // atomic_write_text resolves links. Remove the staged link first.
                if kind.is_symlink() {
                    fs::remove_file(&path)?;
                }
                atomic_write_text(&path, &redacted)?;
            }
        }
    }
    Ok(())
}

crate::native::inputs::required! {
    Node {
        encoding,
        value,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catches_sidecars_and_backup_names_without_matching_arbitrary_suffixes() {
        for name in [
            "gateway-connections.json.lock",
            "gateway-connection-tokens.json.corrupt-1",
        ] {
            assert!(gateway_connection_store(name));
        }
        assert!(!gateway_connection_store("gateway-connections.jsonx"));
        for name in [
            ".cursorrules",
            "CONFIG.YAML.bak-user",
            "a.env.example",
            "a.JS",
        ] {
            assert!(should_redact_export_file(Path::new(name)));
        }
        assert!(!should_redact_export_file(Path::new("session.db")));
    }

    #[test]
    fn masks_all_nested_envelopes_but_preserves_unrelated_fields() {
        let raw = r#"[{"encoding":"plain","value":"a"},{"v":{"encoding":0,"value":"b"}}]"#;
        let value: Value = serde_json::from_str(&mask_secret_envelopes(raw)).unwrap();
        assert_eq!(value[0]["value"], "***");
        assert_eq!(value[1]["v"]["value"], "***");
        let raw = r#"{"value":"title","encoding":"utf8","id":1}"#;
        assert_eq!(mask_secret_envelopes(raw), raw);
    }

    #[test]
    fn forces_local_redaction_and_rejects_machine_credentials() -> io::Result<()> {
        let dir = std::env::temp_dir().join(format!("amateras-scrub-{}", std::process::id()));
        fs::create_dir(&dir)?;
        let path = dir.join("config.yaml.old");
        fs::write(&path, "\u{feff}sample")?;
        scrub_export_secrets(&dir, |text, force| {
            assert!(force);
            Ok(text.replace("sample", "***"))
        })?;
        assert_eq!(fs::read_to_string(path)?, "***");
        fs::write(dir.join(GATEWAY_CONNECTION_STORES[1]), "{}")?;
        assert!(scrub_export_secrets(&dir, |s, _| Ok(s.to_owned())).is_err());
        fs::remove_dir_all(dir)
    }
}
