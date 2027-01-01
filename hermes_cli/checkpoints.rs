//! Explicit, profile-local inspection and maintenance of the checkpoint store.
use super::{
    sizefmt::format_bytes,
    subcommands::_shared::{self, ParseResult, Parsed},
};
use crate::agent::checkpoints::{
    maintenance::{Maintenance, Retention},
    manager::{store_has_head, store_path},
    pruning::LocalGit,
};
use serde_json::{json, Value};
use std::{
    collections::HashSet,
    io::{self, IsTerminal, Write},
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

type Output = Result<String, (i32, String)>;

pub fn parse(words: &[&str]) -> ParseResult {
    _shared::parse(commands(), words)
}
pub(super) fn commands() -> &'static [Value] {
    static COMMANDS: std::sync::OnceLock<[Value; 1]> = std::sync::OnceLock::new();
    COMMANDS.get_or_init(||{
    let limit = json!({"key":"limit","flags":["--limit"],"type":"_non_negative_keep"});
    let force = json!({"key":"force","flags":["-f","--force"],"action":"store_true"});
    let spec = json!({
        "name":"checkpoints","dest":"checkpoints_command",
        "help":"Inspect rollback history. With no action, show status. Destructive actions require confirmation or --force.",
        "children":[
            {"name":"status","help":"Show footprint, projects and archives","args":[limit],"defaults":{"limit":20}},
            {"name":"list","help":"Alias for status","args":[limit],"defaults":{"limit":20}},
            {"name":"prune","help":"Remove old history and reclaim space. Defaults: 7 days, 500 MB. Zero disables the corresponding limit.",
             "defaults":{"retention_days":7,"max_size_mb":500,"keep_orphans":false,"force":false},
             "args":[
                 {"key":"retention_days","flags":["--retention-days"],"type":"_non_negative_keep"},
                 {"key":"max_size_mb","flags":["--max-size-mb"],"type":"_non_negative_keep"},
                 {"key":"keep_orphans","flags":["--keep-orphans"],"action":"store_true"},force
             ]},
            {"name":"clear","help":"Delete all rollback history in this profile","args":[force]},
            {"name":"clear-legacy","help":"Delete only legacy migration archives","args":[force]}
        ]
    });
    [spec]})
}

fn age(ts: &Value, now: f64) -> String {
    let Some(t) = timestamp(ts) else {
        return "—".into();
    };
    let diff = now - t;
    if diff < 0.0 {
        return "now".into();
    }
    for (bound, seconds, suffix) in [(60, 1, "s"), (3600, 60, "m"), (86400, 3600, "h")] {
        if diff < f64::from(bound) {
            return format!("{}{suffix} ago", (diff / f64::from(seconds)) as u64);
        }
    }
    format!("{}d ago", (diff / 86400.0) as u64)
}

fn timestamp(v: &Value) -> Option<f64> {
    v.as_f64()
        .or_else(|| v.as_str()?.parse().ok())
        .filter(|n| n.is_finite())
}

fn display(v: &Value) -> String {
    v.as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or("(unknown)")
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}') {
                '�'
            } else {
                c
            }
        })
        .collect()
}

fn rows<'a>(info: &'a Value, key: &str) -> &'a [Value] {
    info[key].as_array().map(Vec::as_slice).unwrap_or_default()
}

fn newest_first<'a>(items: &'a [Value], field: &str) -> Vec<&'a Value> {
    let mut ordered: Vec<_> = items.iter().collect();
    let time = |r: &Value| timestamp(&r[field]).unwrap_or(0.0);
    ordered.sort_by(|a, b| time(b).total_cmp(&time(a)));
    ordered
}

fn archive_lines(info: &Value) -> Vec<String> {
    newest_first(rows(info, "legacy_archives"), "mtime")
        .into_iter()
        .map(|a| {
            format!(
                "  {:<40}  {:>10}",
                display(&a["name"]),
                format_bytes(&a["size_bytes"])
            )
        })
        .collect()
}

pub fn cmd_status(info: &Value, limit: usize, now: f64) -> String {
    let mut lines = vec![
        format!("Checkpoint base: {}", display(&info["base"])),
        format!(
            "Total size:      {}",
            format_bytes(&info["total_size_bytes"])
        ),
        format!(
            "  store/         {}",
            format_bytes(&info["store_size_bytes"])
        ),
        format!(
            "  legacy-*       {}",
            format_bytes(&info["legacy_size_bytes"])
        ),
        format!("Projects:        {}", info["project_count"]),
    ];
    let projects = newest_first(rows(info, "projects"), "last_touch");
    if !projects.is_empty() {
        lines.push(String::new());
        lines.push(format!(
            "  {:<60}  {:>7}  {:>12}  STATE",
            "WORKDIR", "COMMITS", "LAST TOUCH"
        ));
        for p in projects
            .into_iter()
            .take(if limit == 0 { 20 } else { limit })
        {
            let mut name = display(&p["workdir"]);
            let len = name.chars().count();
            if len > 60 {
                name = format!("…{}", name.chars().skip(len - 59).collect::<String>());
            }
            let commits = p["commits"].as_u64().unwrap_or(0);
            let state = if p["exists"] == true {
                "live"
            } else {
                "orphan"
            };
            lines.push(format!(
                "  {name:<60}  {commits:>7}  {:>12}  {state}",
                age(&p["last_touch"], now)
            ));
        }
    }
    let archives = archive_lines(info);
    if !archives.is_empty() {
        lines.push(format!("\nLegacy archives ({}):", archives.len()));
        lines.extend(archives);
        lines.push("\nClear with: amateras checkpoints clear-legacy".into());
    }
    lines.join("\n")
}

fn orphan_preview(info: &Value) -> (HashSet<String>, Vec<String>) {
    let mut allowed = HashSet::new();
    let mut lines = Vec::new();
    for (group, key) in [("projects", "hash"), ("pre_v2_projects", "path")] {
        for p in rows(info, group).iter().filter(|p| p["exists"] == false) {
            let Some(id) = p[key].as_str().filter(|s| !s.is_empty()) else {
                continue;
            };
            let kind = if key == "hash" {
                format!("{} commit(s)", p["commits"].as_u64().unwrap_or(0))
            } else {
                "pre-v2 shadow repo".into()
            };
            lines.push(format!(
                "  {}  ({kind}, {})",
                display(&p["workdir"]),
                display(&p[key])
            ));
            allowed.insert(id.to_owned());
        }
    }
    (allowed, lines)
}

fn confirm(preview: &str) -> bool {
    let stdin = io::stdin();
    let mut stderr = io::stderr().lock();
    if !stdin.is_terminal() || !stderr.is_terminal() {
        return false;
    }
    if write!(stderr, "{preview}\nProceed? [y/N]: ")
        .and_then(|_| stderr.flush())
        .is_err()
    {
        return false;
    }
    let mut answer = String::new();
    stdin.read_line(&mut answer).is_ok()
        && matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes")
}

fn failure(e: io::Error) -> (i32, String) {
    (2, format!("Checkpoint maintenance failed: {e}"))
}

fn execute(
    store: &Maintenance<'_>,
    args: &Value,
    now: f64,
    confirm: impl FnOnce(&str) -> bool,
) -> Output {
    let action = args["checkpoints_command"].as_str().unwrap_or("status");
    let info = store.store_status().map_err(failure)?;
    let path = display(&info["base"]);
    let total = format_bytes(&info["total_size_bytes"]);
    let archives = rows(&info, "legacy_archives");
    let mut policy = Retention {
        retention_days: args["retention_days"].as_u64().unwrap_or(7),
        max_total_size_mb: args["max_size_mb"].as_u64().unwrap_or(500),
        delete_orphans: args["keep_orphans"] != true,
        orphan_allowlist: None,
    };
    let preview = match action {
        "status" | "list" => {
            let limit = args["limit"].as_u64().unwrap_or(20);
            return Ok(cmd_status(
                &info,
                usize::try_from(limit).unwrap_or(usize::MAX),
                now,
            ));
        }
        "clear" => {
            if !store.base.try_exists().map_err(failure)? {
                return Ok("Nothing to clear — checkpoint base does not exist.".into());
            }
            format!("Delete the ENTIRE checkpoint base at {path}\n  size: {total}\n  projects: {}\n  legacy dirs: {}\nAll rollback history for every working directory will be lost.",
                info["project_count"],archives.len())
        }
        "clear-legacy" => {
            if archives.is_empty() {
                return Ok("No legacy archives to clear.".into());
            }
            format!("Delete {} legacy archive(s) at {path}, total {}?\n{}\nThis removes pre-v2 rollback history.",
                archives.len(),format_bytes(&info["legacy_size_bytes"]),archive_lines(&info).join("\n"))
        }
        "prune" => {
            let mut text = format!("Pruning checkpoint store at {path}\n  retention_days:    {}\n  delete_orphans:    {}\n  max_total_size_mb: {}",
                policy.retention_days,policy.delete_orphans,policy.max_total_size_mb);
            if !store.base.try_exists().map_err(failure)? {
                return Ok(format!("{text}\nNo checkpoint store to prune."));
            }
            if policy.delete_orphans {
                let (allowed, lines) = orphan_preview(&info);
                policy.orphan_allowlist = Some(allowed);
                if !lines.is_empty() {
                    text.push_str(&format!("\n{} unreachable project(s) may be permanently deleted:\n{}\nDisconnected storage or VPN can hide a project. Use --keep-orphans to skip orphan deletion.",
                        lines.len(),lines.join("\n")));
                }
            }
            text.push_str(
                "\nRetention and size limits may remove older history even with --keep-orphans.",
            );
            text
        }
        _ => return Err((2, "Unknown checkpoints action".into())),
    };
    if args["force"] != true {
        if !confirm(&preview) {
            return Err((
                1,
                format!("{preview}\nAborted. Use -f or --force to confirm non-interactively."),
            ));
        }
        if store.store_status().map_err(failure)? != info {
            return Err((
                1,
                "Checkpoint inventory changed. Review it again before proceeding.".into(),
            ));
        }
    }
    match action {
        "clear" => {
            let r = store.clear_all().map_err(failure)?;
            if r["deleted"] != true {
                return Err((2, "Could not clear checkpoint base.".into()));
            }
            Ok(format!(
                "Cleared. Reclaimed {}.",
                format_bytes(&r["bytes_freed"])
            ))
        }
        "clear-legacy" => {
            let r = store.clear_legacy().map_err(failure)?;
            let text = format!(
                "Deleted {} archive(s), reclaimed {}.",
                r["deleted"],
                format_bytes(&r["bytes_freed"])
            );
            if r["errors"] != 0 {
                return Err((
                    2,
                    format!("{text}\nCould not delete {} archive(s).", r["errors"]),
                ));
            }
            Ok(text)
        }
        "prune" => {
            let r = store.prune_checkpoints(&policy, now);
            let text = format!("Scanned:         {}\nDeleted orphan:  {}\nDeleted stale:   {}\nErrors:          {}\nBytes reclaimed: {}",
                r.scanned,r.deleted_orphan,r.deleted_stale,r.errors,format_bytes(&json!(r.bytes_freed)));
            if r.errors > 0 {
                Err((2, text))
            } else {
                Ok(text)
            }
        }
        _ => Err((2, "Unknown checkpoints action".into())),
    }
}

fn git_path() -> PathBuf {
    #[cfg(windows)]
    let paths = [
        r"C:\Program Files\Git\cmd\git.exe",
        r"C:\Program Files\Git\bin\git.exe",
    ];
    #[cfg(not(windows))]
    let paths = [
        "/usr/bin/git",
        "/bin/git",
        "/usr/local/bin/git",
        "/opt/homebrew/bin/git",
    ];
    paths
        .iter()
        .map(|p| PathBuf::from(*p))
        .find(|p| p.is_file())
        .unwrap_or_default()
}

pub fn run(words: &[&str]) -> Output {
    let mut argv: Vec<&str> = vec!["checkpoints"];
    argv.extend_from_slice(words);
    let args = match parse(&argv).map_err(|e| (2, e))? {
        Parsed::Help(help) => return Ok(help),
        Parsed::Args(args) => args,
    };
    let home = crate::amateras_constants::get_amateras_home().map_err(|e| (2, e))?;
    if home
        .components()
        .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return Err((
            2,
            "Resolve the Amateras profile path before managing checkpoints.".into(),
        ));
    }
    if !home.is_absolute() || home.parent().is_none() || home.is_symlink() {
        return Err((
            2,
            "Expected an absolute local Amateras profile directory.".into(),
        ));
    }
    let base = home.join("checkpoints");
    if base.is_symlink() {
        return Err((2, "Refusing a linked checkpoint directory.".into()));
    }
    let git = LocalGit(git_path());
    if git.0.as_os_str().is_empty() && store_has_head(&store_path(&base)) {
        return Err((
            2,
            "Checkpoint history requires Git in a standard installation directory.".into(),
        ));
    }
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|e| (2, e.to_string()))?
        .as_secs_f64();
    execute(&Maintenance::new(&base, &git), &args, now, confirm)
}

crate::native::inputs::fields! {
    @module result_inputs;
    Info {
        legacy_archives => [],
        pre_v2_projects => [],
        projects => [],
    }
}

crate::native::inputs::required! {
    Arch {
        name,
        size_bytes,
    }
    Info {
        base,
        legacy_size_bytes,
        project_count,
        projects,
        store_size_bytes,
        total_size_bytes,
    }
    Result {
        bytes_freed,
        deleted,
        deleted_orphan,
        deleted_stale,
        errors,
        scanned,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn args(words: &[&str]) -> Value {
        let Parsed::Args(v) = parse(words).unwrap() else {
            panic!("expected parsed args")
        };
        v
    }

    #[test]
    fn parser_alias_defaults_and_conflicting_flags() {
        assert!(run(&["--help"]).unwrap().contains("clear-legacy"));
        assert_eq!(args(&["checkpoints", "list", "--limit=2"])["limit"], 2);
        let p = args(&["checkpoints", "prune", "--keep-orphans", "-f"]);
        assert_eq!(p["max_size_mb"], 500);
        assert_eq!(p["retention_days"], 7);
        assert_eq!(p["keep_orphans"], true);
        assert_eq!(p["force"], true);
        assert!(parse(&["checkpoints", "prune", "--retention-days", "-1"]).is_err());
        assert!(parse(&["checkpoints", "clear", "--force=false"]).is_err());
        assert!(parse(&["checkpoints", "list", "-f"]).is_err());
    }

    #[test]
    fn status_orders_projects_and_fences_orphans() {
        let info = json!({"base":"test","projects":[
            {"hash":"aa","workdir":"old","exists":false,"last_touch":10},
            {"hash":"bb","workdir":"日本語\nnew","exists":true,"last_touch":90}
        ],"pre_v2_projects":[{"path":"/shadow","exists":false}]});
        let text = cmd_status(&info, 1, 150.0);
        assert!(text.contains("日本語�new") && text.contains("1m ago") && !text.contains("old"));
        let (ids, _) = orphan_preview(&info);
        assert_eq!(ids, HashSet::from(["aa".to_owned(), "/shadow".to_owned()]));
        assert!(orphan_preview(&json!({})).0.is_empty());
        assert_eq!(age(&Value::Null, 0.0), "—");
        assert_eq!(age(&json!(60), 0.0), "now");
    }

    #[test]
    fn filesystem_cleanup_requires_approval_and_does_not_cross_boundaries() {
        let root = std::env::temp_dir().join(format!(
            "amateras-checkpoint-cli-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&root).unwrap();
        let base = root.join("checkpoints");
        let git = LocalGit(PathBuf::new());
        let store = Maintenance::new(&base, &git);
        let status = args(&["checkpoints"]);
        assert!(execute(&store, &status, 100.0, |_| panic!())
            .unwrap()
            .contains("Projects:        0"));
        assert!(!base.exists());
        let legacy = base.join("legacy-123");
        fs::create_dir_all(&legacy).unwrap();
        fs::write(legacy.join("data"), "0123").unwrap();
        fs::write(base.join("keep"), "current").unwrap();
        fs::write(root.join("other"), "other").unwrap();
        let clear = args(&["checkpoints", "clear"]);
        let prune = args(&["checkpoints", "prune", "--keep-orphans"]);
        let archive = args(&["checkpoints", "clear-legacy"]);
        for command in [&clear, &prune, &archive] {
            assert_eq!(execute(&store, command, 100.0, |_| false).unwrap_err().0, 1);
            assert!(legacy.is_dir());
        }
        assert_eq!(
            execute(&store, &archive, 100.0, |_| {
                fs::create_dir(base.join("legacy-added")).unwrap();
                true
            })
            .unwrap_err()
            .0,
            1
        );
        assert!(legacy.exists());
        let output = execute(&store, &archive, 100.0, |_| true).unwrap();
        assert!(output.contains("Deleted 2 archive(s)"));
        assert!(!legacy.exists() && base.join("keep").is_file());
        let prune = args(&[
            "checkpoints",
            "prune",
            "--force",
            "--retention-days=0",
            "--max-size-mb=0",
        ]);
        assert!(execute(&store, &prune, 100.0, |_| panic!())
            .unwrap()
            .contains("Scanned:"));
        execute(&store, &clear, 100.0, |_| true).unwrap();
        assert!(!base.exists() && root.join("other").is_file());
        fs::remove_dir_all(root).unwrap();
    }
}
