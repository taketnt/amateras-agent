//! Validate installed language packs locally. Only a trusted safe YAML decoder
//! is supplied by the host. Missing reference catalogs are not pack failures.
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

pub type Keys = BTreeSet<String>;
pub type Decoder<'a> = dyn Fn(&str) -> Option<Value> + 'a;

#[derive(Default, Debug)]
pub struct Report {
    pub checks: Vec<(String, bool, String)>,
    pub warnings: Vec<String>,
}

fn valid_id(id: &str) -> bool {
    let mut parts = id.split('-');
    let head = parts.next().unwrap_or_default();
    (2..=3).contains(&head.len())
        && head.bytes().all(|b| b.is_ascii_lowercase())
        && parts.all(|p| {
            (2..=8).contains(&p.len())
                && p.bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        })
}

fn flatten(doc: &Value, prefix: &str, keys: &mut Keys, bad: &mut Keys) {
    match doc {
        Value::Object(fields) => {
            for (key, child) in fields {
                let path = if prefix.is_empty() {
                    key.clone()
                } else {
                    format!("{prefix}.{key}")
                };
                flatten(child, &path, keys, bad);
            }
        }
        Value::String(_) => {
            keys.insert(prefix.into());
        }
        _ => {
            bad.insert(prefix.into());
        }
    }
}

fn read(path: &Path) -> Option<String> {
    if !path.symlink_metadata().ok()?.file_type().is_file() {
        return None;
    }
    let data = fs::read_to_string(path).ok()?;
    Some(data.strip_prefix('\u{feff}').unwrap_or(&data).to_owned())
}

pub fn reference_keys(dir: &Path, surface: &str, yaml: &Decoder<'_>) -> Option<Keys> {
    let file = match surface {
        "core" => "en.yaml",
        "tui" => "_keys.tui.json",
        "desktop" => "_keys.desktop.json",
        _ => return None,
    };
    let data = read(&dir.join(file))?;
    if surface == "core" {
        let doc = yaml(&data)?;
        doc.as_object()?;
        let mut keys = Keys::new();
        flatten(&doc, "", &mut keys, &mut Keys::new());
        return Some(keys);
    }
    let doc: Value = serde_json::from_str(&data).ok()?;
    doc.get("keys")
        .unwrap_or(&doc)
        .as_array()?
        .iter()
        .map(|key| key.as_str().map(str::to_owned))
        .collect()
}

fn check_locale_file(
    file: &Path,
    lang: &str,
    surface: &str,
    reference: Option<&Keys>,
    yaml: &Decoder<'_>,
    report: &mut Report,
) {
    let label = if surface == "core" {
        format!("locale {lang}")
    } else {
        format!("locale {lang}.{surface}")
    };
    let Some(doc) = read(file).and_then(|data| yaml(&data)) else {
        report
            .checks
            .push((label, false, "failed to parse locale".into()));
        return;
    };
    if !doc.is_object() && !doc.is_null() {
        report
            .checks
            .push((label, false, "locale must be a mapping".into()));
        return;
    }
    let mut keys = Keys::new();
    let mut bad = Keys::new();
    if !doc.is_null() {
        flatten(&doc, "", &mut keys, &mut bad);
    }
    if !bad.is_empty() {
        let paths = bad.into_iter().collect::<Vec<_>>().join(", ");
        report
            .checks
            .push((label, false, format!("non-text values at {paths}")));
        return;
    }
    let message = if let Some(known) = reference {
        let unknown: Vec<_> = keys.difference(known).cloned().collect();
        if !unknown.is_empty() {
            report.warnings.push(format!(
                "{label} keys absent from English catalog: {}",
                unknown.join(", ")
            ));
        }
        format!(
            "{} keys, {} match English catalog",
            keys.len(),
            keys.len() - unknown.len()
        )
    } else {
        format!("{} keys, no {surface} reference available", keys.len())
    };
    report.checks.push((label, true, message));
}

pub fn check_language_packs(
    manifest: &Value,
    plugin_dir: &Path,
    references: &Path,
    yaml: &Decoder<'_>,
) -> Report {
    let mut report = Report::default();
    let raw = &manifest["provides_locales"];
    if raw.is_null() {
        return report;
    }
    let mut declared = Vec::new();
    let entries = raw
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_else(|| std::slice::from_ref(raw));
    for item in entries {
        if let Some(id) = item.as_str().or_else(|| item["id"].as_str()) {
            let id = id.trim().to_ascii_lowercase().replace('_', "-");
            if valid_id(&id) && !declared.contains(&id) {
                declared.push(id);
            }
        }
    }
    if declared.is_empty() {
        report
            .checks
            .push(("locales".into(), false, "no valid language id".into()));
        return report;
    }
    let dir = plugin_dir.join("locales");
    let mut found = BTreeMap::<String, Vec<(String, String)>>::new();
    if dir.symlink_metadata().is_ok_and(|m| m.file_type().is_dir()) {
        for file in fs::read_dir(&dir).into_iter().flatten().flatten() {
            if !file.file_type().is_ok_and(|kind| kind.is_file()) {
                continue;
            }
            let name = file.file_name().to_string_lossy().into_owned();
            let Some(stem) = name
                .strip_suffix(".yaml")
                .or_else(|| name.strip_suffix(".yml"))
            else {
                continue;
            };
            let (lang, surface) = stem.split_once('.').unwrap_or((stem, "core"));
            if valid_id(lang) && matches!(surface, "core" | "tui" | "desktop") {
                found
                    .entry(lang.into())
                    .or_default()
                    .push((name.clone(), surface.into()));
            }
        }
    }
    for lang in declared {
        let mut files = found.remove(&lang).unwrap_or_default();
        files.sort();
        if !files.iter().any(|(_, surface)| surface == "core") {
            report.checks.push((
                format!("locale {lang}"),
                false,
                format!("missing locales/{lang}.yaml"),
            ));
            continue;
        }
        for (name, surface) in files {
            let known = reference_keys(references, &surface, yaml);
            check_locale_file(
                &dir.join(name),
                &lang,
                &surface,
                known.as_ref(),
                yaml,
                &mut report,
            );
        }
    }
    if !found.is_empty() {
        let extra = found.into_keys().collect::<Vec<_>>().join(", ");
        report.warnings.push(format!("undeclared locales: {extra}"));
    }
    report
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_text_leaves_and_normalized_ids() {
        let mut keys = Keys::new();
        let mut bad = Keys::new();
        let doc = json!({"group":{"ok":"text","bad":null},"list":[1]});
        flatten(&doc, "", &mut keys, &mut bad);
        assert_eq!(keys, Keys::from(["group.ok".into()]));
        assert_eq!(bad, Keys::from(["group.bad".into(), "list".into()]));
        assert!(valid_id("pt-br"));
        assert!(valid_id("zh-hant-tw"));
        assert!(!valid_id("../en"));
        assert!(!valid_id("abc-a"));
    }

    #[test]
    fn catalog_drift_is_a_warning_and_missing_pack_is_an_error() {
        let dir = std::env::temp_dir().join(format!("amateras-locales-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let local = dir.join("locales");
        fs::create_dir(&local).unwrap();
        fs::write(dir.join("en.yaml"), "{}").unwrap();
        fs::write(local.join("pt-br.yaml"), "\u{feff}{\"x\":\"text\"}").unwrap();
        fs::write(local.join("pt-br.tui.yml"), "{}").unwrap();
        let report = check_language_packs(
            &json!({"provides_locales":[{"id":"PT_BR"},"ja"]}),
            &dir,
            &dir,
            &|data| serde_json::from_str(data).ok(),
        );
        assert_eq!(report.warnings.len(), 1);
        assert_eq!(report.checks.iter().filter(|item| item.1).count(), 2);
        assert_eq!(report.checks.iter().filter(|item| !item.1).count(), 1);
        fs::remove_dir_all(dir).unwrap();
    }
}
