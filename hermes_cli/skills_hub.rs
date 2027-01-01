//! Profile-local inventory. Discovery reads metadata only and never loads a skill.
use super::config_backend::{self, ExpectedVersion};
use super::{
    skills_config::{self, Names},
    subcommands::{_shared::Parsed, skills as arguments},
};
use crate::amateras_constants::get_amateras_home;
use serde_json::{json, Value};
use std::{
    io::{self, IsTerminal},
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
    let mut result = json!({});
    if let Some((meta, _)) = crate::agent::skill_utils::parse_frontmatter(text) {
        for key in ["name", "description", "category", "version"] {
            if let Some(s) = meta[key].as_str() {
                result[key] = json!(plain(s))
            }
        }
    }
    result
}
fn inventory(root: &Path, disabled: &Names) -> io::Result<Vec<Value>> {
    use crate::agent::skill_utils::{Availability, Catalog, Roots, Status};
    let catalog = Catalog::scan(
        &Roots::local(root),
        &Availability {
            disabled: disabled.clone(),
            ..Default::default()
        },
    )?;
    let mut out=catalog.entries().iter().map(|e|{
        json!({"name":e.name,"identifier":e.relative,"source":"local","trust_level":"local",
            "category":e.category,"description":plain(&e.description),
            "enabled":!e.disabled&&e.supported&&e.load_name.is_some(),
            "load_name":e.load_name,"status":match e.status{Status::Unique=>"unique",Status::Ambiguous=>"ambiguous",Status::Shadowed=>"shadowed"}})
    }).collect::<Vec<_>>();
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

fn configure(home: &Path, version: ExpectedVersion, config: &Value, rows: &[Value]) -> Output {
    let disabled = skills_config::get_disabled_skills(config, None, &Names::new());
    let summary = format!(
        "Global disabled skills: {}",
        disabled.into_iter().collect::<Vec<_>>().join(", ")
    );
    if !io::stdin().is_terminal() || rows.is_empty() {
        return Ok(summary);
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
        if rows.iter().filter(|v| v["load_name"] == name).count() != 1 {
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
    config_backend::update_config(home, version, |doc| {
        *doc = edited;
        Ok(())
    })
    .map_err(|e| (1, e))?;
    Ok("Saved local skill selection.".into())
}

type LocalInventory = (Value, ExpectedVersion, Vec<Value>);
fn local_inventory(home: &Path) -> Result<LocalInventory, (i32, String)> {
    if !home.is_absolute() || home.is_symlink() {
        return Err((1, "Invalid profile directory.".into()));
    }
    let (raw, version) = if config_backend::user_config_ignored() {
        (String::new(), ExpectedVersion::Missing)
    } else {
        config_backend::read_versioned(home).map_err(|e| (1, e))?
    };
    let cfg = skills_config::read_selection(&raw).map_err(|s| (1, s.into()))?;
    let disabled = skills_config::get_disabled_skills(&cfg, None, &Names::new());
    let rows = inventory(&home.join("skills"), &disabled).map_err(error)?;
    Ok((cfg, version, rows))
}
pub(crate) fn gateway_inventory() -> Result<Vec<Value>, &'static str> {
    let unavailable = "skills_unavailable";
    let home = get_amateras_home().map_err(|_| unavailable)?;
    local_inventory(&home)
        .map(|(_, _, rows)| rows)
        .map_err(|_| unavailable)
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
    let (cfg, version, mut rows) = local_inventory(home)?;
    match action {
        "config" => return configure(home, version, &cfg, &rows),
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
            rows.retain(|row| crate::tools::skills_hub::local_matches(row, &query));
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

pub fn lookup_skill_metric_sources(key: &str) -> Option<&'static str> {
    match key {
        "official" => Some("catalog"),
        "url" => Some("url"),
        "bundled" => Some("bundled"),
        _ => None,
    }
}

pub fn lookup_diff_status_line(key: &str) -> Option<&'static str> {
    match key {
        "added" => Some("[green]+ only in your copy:[/] {path}"),
        "removed" => Some("[red]- only in stock:[/] {path}"),
        "binary" => Some("[yellow]~ {path}:[/] binary file differs"),
        _ => None,
    }
}

pub fn lookup_trust_style(key: &str) -> Option<&'static str> {
    match key {
        "builtin" => Some("bright_cyan"),
        "trusted" => Some("green"),
        "community" => Some("yellow"),
        "local" => Some("dim"),
        _ => None,
    }
}

crate::native::patterns::compiled!(VALID_NAME_PATTERN, r#"^[a-z][a-z0-9_-]*$"#);

crate::native::patterns::compiled!(VALID_CATEGORY_PATTERN, r#"^[a-z][a-z0-9_/-]*$"#);

crate::native::inputs::fields! {
    Extra {
        security_audits,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        category => "",
        identifier => "",
        install_path => "",
        name => "",
        reason => "",
        source => "",
    }
    Result {
        backed_up,
        backfilled,
        backup_dir,
        ok,
        restored,
        synced || {},
    }
    Row {
        status,
    }
    Snapshot {
        skills => [],
        taps => [],
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    BundleMeta {
        awaiting_name,
        url,
    }
    Existing {
        install_path,
    }
    HubEntry {
        source => "hub",
        trust_level => "community",
    }
}

crate::native::inputs::required! {
    Counts {
        builtin,
        hub,
        local,
    }
    Entry {
        diff,
        identifier,
        install_path,
        name,
        status,
    }
    Existing {
        install_path,
    }
    Preview {
        removed,
        skipped,
    }
    Prov {
        bundle_hash,
        fresh,
        rules,
        scanned_at,
        scanner_version,
        source_url,
    }
    Ref {
        object,
    }
    Res {
        marker,
    }
    Result {
        action,
        backed_up,
        diffs,
        message,
        modified,
        ok,
        path,
        removed,
    }
    Row {
        reason,
    }
    Skill {
        name,
        revoked,
        tier,
    }
    Tap {
        repo,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Attempt {
        failure_class,
        origin,
        registry,
    }
    Fm {
        description => "",
    }
    Installed {
        content_hash => "",
        install_path => "",
    }
    Skill {
        category => "",
    }
    Synced {
        copied,
        updated,
    }
    Tap {
        path => "skills/",
        repo => "",
    }
}

crate::native::inputs::assign! {
    Attempt {
        set_failure_class ["failure_class"],
        set_registry ["registry"],
    }
    BundleMeta {
        set_awaiting_name ["awaiting_name"] => false,
    }
    Out {
        set_skill_md_preview ["skill_md_preview"],
    }
}

crate::native::inputs::checks! {
    Attempt {
        registry_is_unresolved ["registry"] eq => "unresolved",
    }
    Entry {
        status_is_orphaned ["status"] eq => "orphaned",
        status_is_source_unsearched ["status"] eq => "source_unsearched",
        status_is_update_available ["status"] eq => "update_available",
    }
    Result {
        has_backed_up ["backed_up"] truthy,
        has_ok ["ok"] truthy,
    }
    Row {
        status_is_revoked ["status"] eq => "revoked",
    }
}

crate::native::inputs::normalized! {
    Entry {
        source_strip ["source"] trim true false => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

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
