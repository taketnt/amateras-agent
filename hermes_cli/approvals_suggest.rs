//! Explicitly approved terminal history only. Suggestions never authorize an operation.
use crate::approval::{
    allowlist_file::{allowlist_of, KEY},
    detection::{home_fold, patterns, wrappers},
    floors,
};
use crate::persistence::sqlite::conversation::_store::{
    messages_sql::parse_tool_calls, rules::coerce_epoch,
};
use rusqlite::Connection;
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write,
    path::Path,
};
pub const LIFECYCLE: &str = "docker restart/stop/kill (container lifecycle)";
pub const HELP:&str="usage: amateras approvals suggest [--days N] [--min-count N] [--limit N] [--db PATH] [--json] [--apply 1,3]";
pub fn is_unsafe_class(description: &str) -> bool {
    description != LIFECYCLE
}
pub fn normalize_command(command: &str) -> String {
    home_fold::rewrite_resolved_user_home(&home_fold::rewrite_resolved_amateras_home(command))
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}
fn unsafe_binary(first: &str) -> bool {
    let name = first.rsplit('/').next().unwrap_or_default().to_lowercase();
    name.starts_with("mkfs")
        || matches!(
            name.as_str(),
            "rm" | "rmdir"
                | "unlink"
                | "shred"
                | "dd"
                | "fdisk"
                | "parted"
                | "wipefs"
                | "sudo"
                | "doas"
                | "su"
                | "chmod"
                | "chown"
                | "chgrp"
                | "kill"
                | "killall"
                | "pkill"
                | "halt"
                | "shutdown"
                | "reboot"
                | "poweroff"
                | "init"
                | "del"
                | "format"
                | "truncate"
                | "mkswap"
        )
}
pub fn derive_glob(normalized: &str) -> Option<String> {
    if floors::has_allowlist_shell_operator(normalized) {
        return None;
    }
    let mut iter = normalized.split_whitespace();
    let first = iter.next()?;
    if unsafe_binary(first) {
        return None;
    }
    match iter.next() {
        None => Some(first.to_owned()),
        Some(second) if second.starts_with('-') || second.contains(['*', '?', '[', '$']) => {
            Some(format!("{first} *"))
        }
        Some(second) => Some(format!("{first} {second} *")),
    }
}
fn allowed_glob(glob: &str) -> bool {
    let Some((first, rest)) = glob.split_once(' ') else {
        return false;
    };
    matches!(
        first,
        "docker"
            | "/bin/docker"
            | "/usr/bin/docker"
            | "/sbin/docker"
            | "/usr/sbin/docker"
            | "/snap/bin/docker"
    ) && matches!(rest, "restart *" | "stop *" | "kill *")
}
pub(crate) fn container_lifecycle(command: &str) -> bool {
    wrappers::segments(command).is_ok_and(|parts| {
        parts.iter().any(|p| {
            p.program() == "docker"
                && matches!(
                    p.args().first().map(String::as_str),
                    Some("restart" | "stop" | "kill")
                )
        })
    })
}
fn approved(content: &str) -> bool {
    let Some(Ok(v)) = serde_json::Deserializer::from_str(content)
        .into_iter::<Value>()
        .next()
    else {
        return false;
    };
    let Some(note) = v["approval"]
        .as_str()
        .and_then(|s| s.strip_prefix("Command required approval ("))
    else {
        return false;
    };
    note.ends_with(") and was approved by the user.")
        || note.ends_with(") and was approved by the user, then interrupted.")
}
fn bare(v: &Value) -> Option<&str> {
    v.as_str()?
        .split('|')
        .next()
        .map(str::trim)
        .filter(|s| !s.is_empty())
}
/// A single SELECT gives all-time call-id collision detection and the recent approval window the same snapshot.
pub fn scan_approval_history(
    db: &Connection,
    days: i64,
    now: f64,
) -> Result<Vec<(String, String)>, String> {
    if !now.is_finite() {
        return Err("invalid time".into());
    }
    let since = if days <= 0 {
        0.0
    } else {
        now - days as f64 * 86400.
    };
    let mut approved_ids = BTreeSet::new();
    let mut history: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut recent = Vec::new();
    let err = |_: rusqlite::Error| "could not read approval history".to_owned();
    let mut q = db
        .prepare("SELECT session_id,body FROM messages ORDER BY rowid")
        .map_err(err)?;
    let mut rows = q.query([]).map_err(err)?;
    while let Some(row) = rows.next().map_err(err)? {
        let sid: String = row.get(0).map_err(err)?;
        let raw: String = row.get(1).map_err(err)?;
        let v: Value = serde_json::from_str(&raw).map_err(|_| "invalid stored message")?;
        if sid.is_empty() {
            continue;
        }
        let in_window = days <= 0 || coerce_epoch(&v["timestamp"]).is_some_and(|t| t >= since);
        if v["role"] == "tool"
            && in_window
            && v.get("tool_name").unwrap_or(&v["name"]) == "terminal"
        {
            if let Some(id) = bare(&v["tool_call_id"]) {
                if approved(v["content"].as_str().unwrap_or_default()) {
                    approved_ids.insert((sid, id.to_owned()));
                }
            }
        } else if v["role"] == "assistant" {
            let calls = parse_tool_calls(&v["tool_calls"]);
            for call in calls.as_array().into_iter().flatten() {
                let f = &call["function"];
                if f["name"] != "terminal" {
                    continue;
                }
                let Some(id) = bare(&call["id"]) else {
                    continue;
                };
                let args = parse_tool_calls(&f["arguments"]);
                let Some(c) = args["command"].as_str().filter(|s| !s.trim().is_empty()) else {
                    continue;
                };
                history
                    .entry(id.to_owned())
                    .or_default()
                    .insert(c.to_owned());
                if in_window {
                    recent.push((sid.clone(), id.to_owned(), c.to_owned()));
                }
            }
        }
    }
    let mut seen = BTreeSet::new();
    let mut records = Vec::new();
    for (session, id, c) in recent {
        if !approved_ids.contains(&(session, id.clone()))
            || history.get(&id).is_none_or(|set| set.len() != 1)
            || !seen.insert(id)
        {
            continue;
        }
        if container_lifecycle(&c)
            && patterns::detect_hardline_command(&c).is_none()
            && patterns::detect_content_rule_keys(&c).is_empty()
        {
            records.push((c, LIFECYCLE.to_owned()));
        }
    }
    Ok(records)
}
#[derive(Clone, Debug)]
pub struct Proposal {
    pub pattern: String,
    pub count: usize,
    pub classes: BTreeSet<String>,
    pub examples: Vec<String>,
}
impl Proposal {
    pub fn to_dict(&self, n: usize) -> Value {
        json!({"n":n,"pattern":self.pattern,"kind":"glob","count":self.count,"classes":self.classes,"examples":self.examples})
    }
}
pub fn build_proposals(
    records: &[(String, String)],
    existing: &BTreeSet<String>,
    min_count: usize,
    limit: usize,
    redact: impl Fn(&str) -> String,
) -> Vec<Proposal> {
    let mut by = BTreeMap::new();
    for (command, class) in records {
        if is_unsafe_class(class) || floors::has_allowlist_shell_operator(command) {
            continue;
        }
        let normalized = normalize_command(command);
        let Some(pattern) = derive_glob(&normalized) else {
            continue;
        };
        if !allowed_glob(&pattern)
            || existing.contains(&pattern)
            || floors::matching_permanent_allowlist_entry(command, [pattern.as_str()]).is_none()
        {
            continue;
        }
        let masked = redact(&normalized);
        if masked.chars().any(char::is_control) || derive_glob(&masked).as_ref() != Some(&pattern) {
            continue;
        }
        let p = by.entry(pattern.clone()).or_insert_with(|| Proposal {
            pattern,
            count: 0,
            classes: BTreeSet::new(),
            examples: Vec::new(),
        });
        p.count += 1;
        p.classes.insert(class.clone());
        let short = if masked.chars().count() > 100 {
            masked.chars().take(97).collect::<String>() + "..."
        } else {
            masked.trim().into()
        };
        if p.examples.len() < 3 && !p.examples.contains(&short) {
            p.examples.push(short);
        }
    }
    let mut values: Vec<_> = by
        .into_values()
        .filter(|p| p.count >= min_count.max(1))
        .collect();
    values.sort_by(|a, b| {
        b.count
            .cmp(&a.count)
            .then_with(|| a.pattern.cmp(&b.pattern))
    });
    values.truncate(limit.max(1));
    values
}
pub fn parse_apply_indices(spec: &str, total: usize) -> Result<Vec<usize>, String> {
    let mut out = Vec::new();
    for raw in spec.split(',').map(str::trim).filter(|x| !x.is_empty()) {
        let n = raw
            .parse::<i64>()
            .map_err(|_| format!("invalid selection {raw:?} — expected numbers like 1,3"))?;
        if n < 1 || n as u64 > total as u64 {
            return Err(format!("selection {n} out of range (1..{total})"));
        }
        let index = n as usize - 1;
        if !out.contains(&index) {
            out.push(index);
        }
    }
    if out.is_empty() {
        return Err("no valid selections in --apply".into());
    }
    Ok(out)
}
/// The caller must authorize the requested profile and store. An absent writer never changes policy.
pub trait SuggestionHost {
    fn history(&self, requested: Option<&Path>) -> Result<(String, &Connection), String>;
    fn configuration(&self) -> Result<Value, String>;
    fn redact(&self, command: &str) -> String {
        let prefix = command
            .split_whitespace()
            .take(2)
            .collect::<Vec<_>>()
            .join(" ");
        format!("{prefix} REDACTED")
    }
    /// Confirm the exact patterns with the operator, compare the expected field,
    /// save and reload in one authorized operation. Do not treat indices as permission.
    fn confirm_and_save(
        &mut self,
        _expected: Option<&Value>,
        _selected: &[String],
        _merged: &BTreeSet<String>,
    ) -> Result<(), String> {
        Err("explicit policy authorization required".into())
    }
}
fn suggest(words: &[&str], host: &mut dyn SuggestionHost) -> Result<String, String> {
    let (mut days, mut minimum, mut limit) = (90i64, 2i64, 20i64);
    let mut as_json = false;
    let mut apply = None;
    let mut path = None;
    let mut iter = words.iter().copied();
    while let Some(w) = iter.next() {
        if matches!(w, "--help" | "-h") {
            return Ok(HELP.into());
        }
        if w == "--json" {
            as_json = true;
            continue;
        }
        let (key, inline) = w.split_once('=').map_or((w, None), |(k, v)| (k, Some(v)));
        let v = inline.or_else(|| iter.next()).ok_or(HELP)?;
        match key {
            "--days" => days = v.parse().map_err(|_| HELP)?,
            "--min-count" => minimum = v.parse().map_err(|_| HELP)?,
            "--limit" => limit = v.parse().map_err(|_| HELP)?,
            "--apply" => apply = Some(v),
            "--db" => path = Some(Path::new(v)),
            _ => return Err(HELP.into()),
        }
    }
    let cfg = host.configuration()?;
    if !cfg.is_object() {
        return Err("invalid configuration".into());
    }
    let existing = allowlist_of(&cfg);
    let (shown, db) = host.history(path)?;
    let history = scan_approval_history(db, days, crate::cron::jobs_time::now_epoch())?;
    let proposals = build_proposals(
        &history,
        &existing,
        minimum.max(1) as usize,
        limit.max(1) as usize,
        |c| host.redact(c),
    );
    if let Some(spec) = apply {
        if super::kanban_db_connect::delegated_child() {
            return Err("delegated policy changes refused".into());
        }
        if let Some(v) = cfg.get(KEY) {
            let valid = if let Some(raw) = v.as_str() {
                serde_json::from_str::<Vec<String>>(raw).is_ok()
            } else {
                serde_json::from_value::<Vec<String>>(v.clone()).is_ok()
            };
            if !valid {
                return Err("invalid current command allowlist".into());
            }
        }
        let indices = parse_apply_indices(spec, proposals.len())
            .map_err(|e| format!("--apply error: {e}"))?;
        let selected: Vec<_> = indices
            .into_iter()
            .map(|i| proposals[i].pattern.clone())
            .collect();
        let mut merged = existing;
        merged.extend(selected.iter().cloned());
        host.confirm_and_save(cfg.get(KEY), &selected, &merged)?;
        if as_json {
            return Ok(json!({"applied":selected,"allowlist_size":merged.len()}).to_string());
        }
        return Ok(format!("Added to command_allowlist:\n  + {}\n\ncommand_allowlist now has {} entries (~/.amateras/config.yaml).",selected.join("\n  + "),merged.len()));
    }
    if as_json {
        return Ok(json!({"db":shown,"days":days,"proposals":proposals.iter().enumerate().map(|(i,p)|p.to_dict(i+1)).collect::<Vec<_>>()} ).to_string());
    }
    let window = if days <= 0 {
        "all history".into()
    } else {
        format!("last {days} days")
    };
    if proposals.is_empty() {
        return Ok(format!("No allowlist candidates found in approval history ({window}).\nEither nothing dangerous was approved often enough (see --min-count/--days), or the approved classes are excluded for safety."));
    }
    let mut out =
        format!("Proposed command_allowlist additions (from approval history, {window}):\n\n");
    for (i, p) in proposals.iter().enumerate() {
        let _ = writeln!(out, "  {}. {}    — approved {}x", i + 1, p.pattern, p.count);
        for c in &p.classes {
            let _ = writeln!(out, "       class: {c}");
        }
        for e in &p.examples {
            let _ = writeln!(out, "       e.g. {e}");
        }
    }
    out.push_str(
        "\nNothing has been changed. Select entries with amateras approvals suggest --apply 1,3.",
    );
    Ok(out)
}
pub fn run(words: &[&str], host: &mut dyn SuggestionHost) -> Result<String, (i32, String)> {
    suggest(words, host).map_err(|e| (1, e))
}

pub const ORDERED_SYSTEM_BIN_DIRS: &[&str] =
    &["/usr/bin", "/bin", "/usr/sbin", "/sbin", "/snap/bin"];

crate::native::inputs::fields! {
    @module result_inputs;
    Call {
        function,
        id,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Args {
        command,
    }
    Fn {
        arguments,
        name,
    }
    Payload {
        approval,
    }
}

crate::native::inputs::checks! {
    Fn {
        name_is_not_terminal ["name"] ne => "terminal",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_proposals_and_indices() {
        let rows = [
            "docker restart alpha",
            "docker restart beta",
            "docker restart foo; echo ok",
            "docker  restart foo",
            "docker stop abc",
            "/usr/local/bin/docker restart foo",
        ]
        .into_iter()
        .map(|s| (s.to_owned(), LIFECYCLE.into()))
        .collect::<Vec<_>>();
        let p = build_proposals(&rows, &BTreeSet::new(), 2, 20, str::to_owned);
        assert_eq!(p.len(), 1);
        assert_eq!(p[0].count, 2);
        assert_eq!(p[0].pattern, "docker restart *");
        assert_eq!(parse_apply_indices("2, 1,2", 2).unwrap(), [1, 0]);
        assert!(parse_apply_indices("2,3", 2).is_err());
        assert!(derive_glob("sudo echo ok").is_none());
        assert!(derive_glob("docker restart a && echo b").is_none());
    }
    #[test]
    fn require_manual_note_and_unique_call_id() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE messages(session_id TEXT,body TEXT)")
            .unwrap();
        let put = |session: &str, v: Value| {
            db.execute(
                "INSERT INTO messages VALUES(?,?)",
                rusqlite::params![session, v.to_string()],
            )
            .unwrap();
        };
        let call = |command: &str| json!({"role":"assistant","tool_calls":[{"id":"x|end","function":{"name":"terminal","arguments":json!({"command":command}).to_string()}}]});
        let result = json!({"role":"tool","tool_call_id":"x","name":"terminal","content":format!("{}\nnotice",json!({"approval":"Command required approval (test) and was approved by the user."}))});
        put("a", call("docker stop example"));
        put("b", result.clone());
        assert!(scan_approval_history(&db, 0, 100.).unwrap().is_empty());
        put("a", result);
        assert_eq!(scan_approval_history(&db, 0, 100.).unwrap().len(), 1);
        put("c", call("docker restart different"));
        assert!(scan_approval_history(&db, 0, 100.).unwrap().is_empty());
    }
}
