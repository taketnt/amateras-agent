//! Verification evidence derived only from paired tool calls and results.
use crate::session_rules::{
    tool_outcomes::is_unfinished_tool_result,
    turns::{ordered_tool_call_uids, TOOL_CALL_UID, TOOL_CALL_UIDS},
};
use serde_json::{json, Value};
use std::{collections::HashSet, path::Path};
pub const NOTE: &str =
    "Recorded by Amateras from tool results. Recheck after subsequent or shared edits.";
fn decode(v: &Value) -> Option<Value> {
    let v = if let Some(parts) = v.as_array() {
        parts.iter().find_map(|p| p.get("text"))?
    } else {
        v
    };
    if v.is_object() {
        return Some(v.clone());
    }
    serde_json::from_str::<Value>(v.as_str()?)
        .ok()
        .filter(Value::is_object)
}
struct Record {
    at: usize,
    name: String,
    args: Value,
    id: Option<String>,
    uid: Option<String>,
    answered: bool,
    result: Option<Value>,
}
fn paired(messages: &[Value]) -> Vec<Record> {
    let mut out: Vec<Record> = vec![];
    let mut start = 0;
    let mut seen = HashSet::new();
    for (at, row) in messages.iter().enumerate() {
        if row["role"] == "assistant" {
            start = out.len();
            let Some(calls) = row["tool_calls"].as_array() else {
                continue;
            };
            for (call, uid) in calls
                .iter()
                .zip(ordered_tool_call_uids(calls, &row[TOOL_CALL_UIDS]))
            {
                if let Some(s) = uid {
                    seen.insert(s);
                }
                let f = &call["function"];
                out.push(Record {
                    at,
                    name: f["name"].as_str().unwrap_or("").into(),
                    args: decode(&f["arguments"]).unwrap_or_else(|| json!({})),
                    id: call["id"].as_str().map(str::to_owned),
                    uid: uid.map(str::to_owned),
                    answered: false,
                    result: None,
                });
            }
        } else if row["role"] == "tool" {
            let uid = row[TOOL_CALL_UID].as_str().filter(|s| seen.contains(s));
            let id = row["tool_call_id"].as_str().filter(|s| !s.is_empty());
            if let Some(r) = out[start..].iter_mut().find(|r| {
                !r.answered
                    && if uid.is_some() {
                        uid == r.uid.as_deref()
                    } else {
                        id.is_some() && id == r.id.as_deref()
                    }
            }) {
                r.at = at;
                r.answered = true;
                if !is_unfinished_tool_result(row) {
                    r.result = decode(&row["content"])
                }
            }
        }
    }
    out.sort_by_key(|r| r.at);
    out
}
fn check(raw: &str) -> bool {
    if raw.contains([
        '|', '&', ';', '>', '<', '\n', '$', '\u{60}', '\\', '\'', '"',
    ]) {
        return false;
    }
    let mut words: Vec<_> = raw.split_whitespace().collect();
    if words.iter().any(|s| {
        matches!(
            *s,
            "--help"
                | "-h"
                | "--version"
                | "--collect-only"
                | "--co"
                | "--list"
                | "--fixtures"
                | "--markers"
                | "--setup-only"
                | "--setup-plan"
                | "--listTests"
                | "--print-config"
                | "--showConfig"
                | "--notest"
                | "--no-run"
                | "-l"
                | "--exit-zero"
                | "-i"
                | "--ignore-errors"
                | "--if-present"
                | "--fix"
                | "--unsafe-fixes"
                | "--passWithNoTests"
                | "--suppress-no-test-exit-code"
                | "--watch"
                | "--install-types"
        )
    }) {
        return false;
    }
    if matches!(words.first().copied(), Some("npx" | "uvx" | "bunx")) {
        words.remove(0);
    }
    if words.starts_with(&["python", "-m"])
        || words.starts_with(&["python3", "-m"])
        || words.starts_with(&["uv", "run"])
    {
        words.drain(..2);
    }
    let Some(bin) = words.first().and_then(|s| s.rsplit('/').next()) else {
        return false;
    };
    let sub = words.get(1).copied().unwrap_or("");
    match bin {
        "pytest" | "py.test" | "tox" | "nox" | "vitest" | "jest" | "mocha" | "mypy" | "pyright"
        | "eslint" | "ctest" | "tsc" => true,
        "cargo" => matches!(sub, "test" | "check" | "clippy" | "build"),
        "go" => matches!(sub, "test" | "vet" | "build"),
        "ruff" => matches!(sub, "check" | "format"),
        "make" => matches!(sub, "test" | "check" | "lint"),
        "mvn" => matches!(sub, "test" | "verify"),
        "gradle" | "gradlew" => matches!(sub, "test" | "check"),
        "dotnet" => matches!(sub, "test" | "build"),
        "playwright" => sub == "test",
        "npm" | "pnpm" | "yarn" | "bun" => matches!(
            if sub == "run" {
                words.get(2).copied().unwrap_or("")
            } else {
                sub
            },
            "test" | "lint" | "typecheck" | "check" | "build"
        ),
        _ => false,
    }
}
fn verdict(text: &str) -> (&str, bool) {
    let mut line = "";
    let mut bad = false;
    for s in text.lines() {
        let words: Vec<_> = s.split_whitespace().collect();
        let failure = words.windows(2).any(|p| {
            p[0].parse::<u64>().is_ok_and(|v| v > 0)
                && matches!(
                    p[1].trim_end_matches([',', ';', '.']),
                    "failed" | "errors" | "error" | "failing"
                )
        }) || words.iter().any(|s| {
            matches!(
                s.trim_end_matches(':'),
                "FAIL" | "FAILED" | "ERROR" | "Error"
            )
        }) || s.contains("would be reformatted")
            || s.contains("Traceback (most recent call last)");
        if failure
            || s.contains(" passed")
            || s.contains("test result:")
            || s.starts_with("OK")
            || s.starts_with("Ran ")
        {
            line = s
        }
        bad |= failure;
    }
    (line, bad)
}
pub fn build_receipts(
    messages: &[Value],
    since: usize,
    redact: impl Fn(&str) -> String,
) -> Option<Value> {
    let mut files = vec![];
    let mut runs: Vec<(usize, String, Value)> = vec![];
    let mut last = None;
    let short = |s: &str| redact(s).chars().take(200).collect::<String>();
    for record in paired(messages) {
        match record.name.as_str() {
            "execute_code" | "delegate_task" => last = Some(record.at),
            "patch" | "write_file" => {
                if let Some(result) = record.result {
                    if !result["error"].is_null()
                        || result["success"] == false
                        || result["no_change"] == true
                    {
                        continue;
                    }
                    let paths = result["files_modified"]
                        .as_array()
                        .map(Vec::as_slice)
                        .filter(|a| !a.is_empty())
                        .unwrap_or_else(|| std::slice::from_ref(&record.args["path"]));
                    for path in paths
                        .iter()
                        .filter_map(Value::as_str)
                        .filter(|s| !s.is_empty())
                    {
                        let path = redact(path);
                        if !files.contains(&path) {
                            files.push(path)
                        }
                    }
                }
                last = Some(record.at);
            }
            "terminal" if record.answered && record.args["background"] != true => {
                let raw = record.args["command"].as_str().unwrap_or("");
                if !check(raw) {
                    continue;
                }
                let key = format!(
                    "{}\0{}",
                    record.args["workdir"],
                    raw.split_whitespace().collect::<Vec<_>>().join(" ")
                );
                let mut row = json!({"command":short(raw),"exit_code":null,"passed":null,"result":"(result no longer readable)"});
                if let Some(result) = record.result {
                    let Some(code) = result["exit_code"].as_i64() else {
                        continue;
                    };
                    let (line, bad) = verdict(result["output"].as_str().unwrap_or(""));
                    row["exit_code"] = json!(code);
                    row["passed"] = json!(code == 0 && !bad && result["error"].is_null());
                    row["result"] = json!(short(line));
                }
                if let Some(dir) = record.args["workdir"].as_str() {
                    row["cwd"] = json!(short(dir))
                }
                runs.retain(|(_, k, _)| k != &key);
                runs.push((record.at, key, row))
            }
            _ => {}
        }
    }
    if files.is_empty() && runs.is_empty() {
        return None;
    }
    let mut kept = vec![];
    let mut stale = None;
    for (at, _, mut run) in runs {
        let current = at >= since && last.is_none_or(|t| at > t);
        run["current"] = json!(current);
        if current {
            kept.push(run)
        } else {
            stale = Some(run)
        }
    }
    if kept.is_empty() {
        kept.extend(stale)
    }
    if kept.len() > 6 {
        kept.drain(..kept.len() - 6);
    }
    let mut out = json!({"runs":kept});
    if !kept.is_empty() {
        out["note"] = json!(NOTE)
    }
    if files.len() > 12 {
        out["files_changed_total"] = json!(files.len())
    }
    let mut root = if files.len() > 1 && files.iter().all(|f| Path::new(f).is_absolute()) {
        Path::new(&files[0]).parent()
    } else {
        None
    };
    while let Some(dir) = root {
        if files.iter().all(|f| Path::new(f).starts_with(dir)) {
            break;
        }
        root = dir.parent()
    }
    let root = root.filter(|dir| dir.parent().is_some());
    if let Some(p) = root {
        out["root"] = json!(short(&p.to_string_lossy()))
    }
    out["files_changed"] = Value::Array(
        files
            .iter()
            .take(12)
            .map(|file| {
                let s = root
                    .and_then(|p| Path::new(file).strip_prefix(p).ok())
                    .and_then(Path::to_str)
                    .unwrap_or(file);
                json!(s
                    .chars()
                    .skip(s.chars().count().saturating_sub(200))
                    .collect::<String>())
            })
            .collect(),
    );
    Some(out)
}
pub fn mark_shared_workspace(results: &mut [Value]) {
    let shared = |v: &Value| {
        v.is_object()
            && (v["worktree"].is_null() || v["worktree"] == false || v["worktree"] == json!({}))
    };
    if results.iter().filter(|v| shared(v)).count() < 2 {
        return;
    }
    for entry in results.iter_mut().filter(|v| shared(v)) {
        if !entry["checks"].is_object() {
            continue;
        }
        entry["checks"]["sibling_edits"] = json!(true);
        if let Some(runs) = entry["checks"]["runs"].as_array_mut() {
            for r in runs.iter_mut().filter(|r| r.is_object()) {
                r["current"] = json!(false)
            }
        }
    }
}
pub fn receipt_lines(entry: &Value) -> Vec<String> {
    let mut lines = vec![];
    let checks = &entry["checks"];
    for r in checks["runs"].as_array().into_iter().flatten() {
        if lines.is_empty() {
            lines.push(format!("Checks it ran — {NOTE}"))
        }
        let status = match r["passed"].as_bool() {
            Some(true) => "passed",
            Some(false) => "FAILED",
            None => "UNVERIFIED",
        };
        let state = if r["current"] == true {
            "current"
        } else if checks["sibling_edits"] == true {
            "STALE (shared workspace)"
        } else {
            "STALE"
        };
        lines.push(format!(
            "[{status}, {state}] exit {}: {} {}",
            r["exit_code"],
            r["command"].as_str().unwrap_or(""),
            r["result"].as_str().unwrap_or("")
        ));
    }
    if let Some(files) = checks["files_changed"].as_array().filter(|f| !f.is_empty()) {
        let count = checks["files_changed_total"]
            .as_u64()
            .unwrap_or(files.len() as u64);
        lines.push(format!(
            "Files changed ({count}) {}: {}",
            checks["root"].as_str().unwrap_or(""),
            files
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(", ")
        ))
    }
    lines
}

pub fn matches_shells(value: &str) -> bool {
    matches!(value, "bash" | "sh" | "zsh")
}

pub fn matches_uv_run_flags(value: &str) -> bool {
    matches!(
        value,
        "--frozen"
            | "--locked"
            | "--no-sync"
            | "--no-project"
            | "--isolated"
            | "--offline"
            | "--active"
            | "-q"
            | "--quiet"
            | "--all-extras"
            | "--dev"
            | "--no-dev"
            | "--"
    )
}

crate::native::patterns::compiled!(OPTS_ENV_PATTERN, r#"(?:^|\s)\w*OPTS\w*="#);

crate::native::patterns::compiled!(PYTHON_PATTERN, r#"^python[\d.]*$"#);

crate::native::patterns::compiled!(
    SETUP_PATTERN,
    r#"^(?:cd\s+\S+\s*(?:&&|;)\s*|[A-Za-z_][A-Za-z0-9_]*=[^\s'\x22]*\s+)+"#
);

crate::native::inputs::fields! {
    Args {
        background,
        command || "",
    }
    Msg {
        content,
        role,
        tool_call_id,
        tool_calls,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Call {
        function,
        id,
    }
    Entry {
        checks,
    }
    Result {
        error,
        exit_code,
        files_modified,
        no_change,
        output || "",
        success => true,
    }
    Run {
        command,
        current,
        cwd,
        exit_code,
        passed,
        result,
    }
}

crate::native::inputs::required! {
    Receipts {
        root,
    }
    Record {
        args,
        at,
        name,
        result,
    }
    Run {
        current,
        cwd,
        result,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Rest {
        format ["format"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Checks {
        runs,
    }
    Fn {
        arguments,
        name || "",
    }
    Receipts {
        files_changed || [],
        files_changed_total,
        root,
        runs,
        sibling_edits,
    }
}

crate::native::inputs::assign! {
    Checks {
        set_sibling_edits ["sibling_edits"] => true,
    }
    Out {
        set_files_changed_total ["files_changed_total"],
        set_note ["note"],
    }
    Run {
        set_current ["current"] => false,
    }
}

crate::native::inputs::checks! {
    Msg {
        role_is_assistant ["role"] eq => "assistant",
        role_is_tool ["role"] eq => "tool",
    }
    Result {
        has_error ["error"] truthy,
        has_no_change ["no_change"] truthy,
    }
}
