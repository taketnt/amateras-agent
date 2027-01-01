//! Desktop publication plans. Only the host can supply an inventory or
//! atomically replace a folder under its authorized desktop root.
use super::{
    desktop_plugin_halves::{check_desktop_tree, digest, ROOT_LAYOUT_SKIP},
    plugins_cmd_inspect::{text_param, ReviewedSource},
    plugins_cmd_install::snapshot_generation,
};
use serde_json::{json, Value};
use std::path::{Component, Path};

pub fn checked_name(raw: &str) -> Result<&str, &'static str> {
    let name = raw.trim();
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    let device = matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$" | "CLOCK$"
    ) || ["COM", "LPT"].iter().any(|prefix| {
        stem.strip_prefix(prefix).is_some_and(|v| {
            v.chars().count() == 1
                && v.chars()
                    .all(|c| c.is_ascii_digit() || matches!(c, '¹' | '²' | '³'))
        })
    });
    if name.is_empty()
        || device
        || name.starts_with('.')
        || name.ends_with('.')
        || name.chars().count() > 128
        || name.contains(['/', '\\', ':'])
        || name.chars().any(char::is_control)
    {
        Err("invalid_desktop_name")
    } else {
        Ok(name)
    }
}

fn target(snapshot: &Value, folder: &str) -> Result<Value, &'static str> {
    let generation = snapshot_generation(snapshot)?;
    let root = Path::new(
        snapshot["desktop_root"]
            .as_str()
            .ok_or("missing_desktop_root")?,
    );
    if !root.is_absolute()
        || root.components().any(|p| p == Component::ParentDir)
        || root.file_name().is_none()
    {
        return Err("invalid_desktop_root");
    }
    let installed = snapshot["desktop_installed"]
        .as_object()
        .ok_or("missing_desktop_inventory")?;
    if installed
        .keys()
        .any(|k| k != folder && k.eq_ignore_ascii_case(folder))
    {
        return Err("exists");
    }
    let old = installed.get(folder);
    if old.is_some_and(|v| {
        v["regular"] != true || v["owned"] != true || digest(v, "digest").is_none()
    }) {
        return Err("unowned_desktop");
    }
    Ok(
        json!({"generation":generation,"name":folder,"path":root.join(folder),
        "expected_digest":old.map(|v|&v["digest"])}),
    )
}

pub fn desktop_install_plan(
    source: &ReviewedSource<'_>,
    params: &Value,
) -> Result<Value, &'static str> {
    let staged = source.staged;
    if text_param(params, "ref")?.is_empty()
        || !source.report["sha"].as_str().is_some_and(|s| {
            params["ref"]
                .as_str()
                .is_some_and(|r| r.trim().eq_ignore_ascii_case(s))
        })
    {
        return Err("source_moved");
    }
    if staged["scan"] != "clean" || staged["compatible"] != true {
        return Err("desktop_not_approved");
    }
    let layout = check_desktop_tree(&source.files, staged)?;
    let paired = source.report["agent"] == true;
    let name = if paired {
        source.name
    } else {
        source.report["desktop_name"]
            .as_str()
            .ok_or("missing_desktop")?
    };
    let folder = checked_name(name)?;
    let mut plan = target(source.snapshot, folder)?;
    let old = &source.snapshot["desktop_installed"][folder];
    let force = params["force"] == true;
    let adopt = source.catalog
        && !paired
        && !force
        && old.is_object()
        && old["package"].is_null()
        && digest(staged, "desktop_digest").is_some_and(|sha| old["desktop_digest"] == sha);
    if !old.is_null() && !force && !adopt {
        return Err("exists");
    }
    plan["action"] = json!("install_desktop");
    plan["adopt_only"] = json!(adopt);
    plan["force"] = json!(force);
    plan["source_name"] = json!(source.name);
    plan["source"] = json!(super::plugins_cmd_git::canonical_source(
        staged["repo"].as_str().unwrap_or_default(),
        staged["subdir"].as_str()
    )?);
    plan["revision"] = source.report["sha"].clone();
    plan["digest"] = staged["digest"].clone();
    plan["desktop_digest"] = staged["desktop_digest"].clone();
    plan["layout"] = json!(layout);
    plan["skip"] = if layout.is_empty() {
        json!(ROOT_LAYOUT_SKIP)
    } else {
        json!([])
    };
    plan["package"] = json!(paired.then_some(source.name));
    plan["catalog_name"] = json!((!paired && source.catalog).then_some(source.name));
    Ok(plan)
}

pub fn desktop_removal_plan(
    snapshot: &Value,
    name: &str,
    force: bool,
) -> Result<Value, &'static str> {
    let name = checked_name(name)?;
    let mut plan = target(snapshot, name)?;
    let old = &snapshot["desktop_installed"][name];
    if !old.is_object() {
        return Err("missing_desktop");
    }
    if !old["package"].is_null() {
        let package = checked_name(old["package"].as_str().ok_or("invalid_package")?)?;
        if !force {
            return Err("paired_desktop");
        }
        plan["unpaired_from"] = json!(package);
    }
    plan["force"] = json!(force);
    plan["action"] = json!("remove_desktop");
    Ok(plan)
}
