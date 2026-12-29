//! /cron text interface. Only the profile owner may authorize and dispatch a request.
use crate::cron::{job_definition::JobStore, session_notes::note_undo_removal};
use serde_json::{json, Value};

pub trait CronHost {
    type Store: JobStore;
    fn store(&self) -> &Self::Store;
    fn authorize(&self, request: &Value) -> bool;
    fn dispatch(&mut self, request: &Value) -> Result<Value, String>;
    fn next_run_row(&self, job: &Value) -> (String, String);
    fn run_outcome(&self, job: &Value) -> String;
}

fn call(host: &mut impl CronHost, request: Value) -> Result<Value, String> {
    if !host.authorize(&request) {
        return Err("permission_denied".into());
    }
    let reply = host.dispatch(&request)?;
    if reply["success"] != true {
        return Err(reply["error"]
            .as_str()
            .unwrap_or("cron request failed")
            .to_owned());
    }
    Ok(reply)
}

fn split(arg: &str) -> Result<Vec<String>, String> {
    let mut tokens = Vec::new();
    let mut token = String::new();
    let mut quote = None;
    let mut started = false;
    let mut chars = arg.chars();
    while let Some(c) = chars.next() {
        if quote == Some(c) {
            quote = None;
        } else if c == '\\' && quote != Some('\'') {
            let next = chars.next().ok_or("No escaped character")?;
            if quote == Some('"') && !matches!(next, '"' | '\\') {
                token.push('\\');
            }
            token.push(next);
            started = true;
        } else if quote.is_none() && matches!(c, '\'' | '"') {
            quote = Some(c);
            started = true;
        } else if quote.is_none() && c.is_ascii_whitespace() {
            if started {
                tokens.push(std::mem::take(&mut token));
                started = false;
            }
        } else {
            token.push(c);
            started = true;
        }
    }
    if quote.is_some() {
        return Err("No closing quotation".into());
    }
    if started {
        tokens.push(token);
    }
    Ok(tokens)
}

pub fn parse_cron_flags(tokens: &[String]) -> Result<Value, String> {
    let mut opts = json!({"name":null,"deliver":null,"repeat":null,"prompt":null,"schedule":null,
        "skills":[],"add_skills":[],"remove_skills":[],"clear_skills":false,"all":false,"positionals":[]});
    let mut words = tokens.iter().peekable();
    while let Some(token) = words.next() {
        let arg = token.as_str();
        let key = match arg {
            "--clear-skills" | "--all" => {
                opts[arg[2..].replace('-', "_")] = json!(true);
                continue;
            }
            "--skill" => "skills",
            "--add-skill" => "add_skills",
            "--remove-skill" => "remove_skills",
            "--name" | "--deliver" | "--repeat" | "--prompt" | "--schedule" => &arg[2..],
            _ => "positionals",
        };
        if key == "positionals" || words.peek().is_none() {
            opts["positionals"]
                .as_array_mut()
                .unwrap()
                .push(json!(token));
            continue;
        }
        let value = words.next().unwrap();
        if key == "repeat" {
            opts[key] = json!(value
                .trim()
                .parse::<i64>()
                .map_err(|_| "repeat must be an integer")?);
        } else if let Some(items) = opts[key].as_array_mut() {
            let value = value.trim();
            if !value.is_empty() && !items.iter().any(|v| v == value) {
                items.push(json!(value));
            }
        } else {
            opts[key] = json!(value);
        }
    }
    Ok(opts)
}

fn strings<'a>(v: &'a Value, key: &str) -> Vec<&'a str> {
    v[key]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect()
}

fn edit_skills(opts: &Value, existing: &Value) -> Value {
    if opts["clear_skills"] == true {
        return json!([]);
    }
    if !strings(opts, "skills").is_empty() {
        return opts["skills"].clone();
    }
    let remove = strings(opts, "remove_skills");
    let add = strings(opts, "add_skills");
    if add.is_empty() && remove.is_empty() {
        return Value::Null;
    }
    let mut skills = strings(existing, "skills");
    if skills.is_empty() {
        skills.extend(existing["skill"].as_str().filter(|s| !s.is_empty()));
    }
    skills.retain(|s| !remove.contains(s));
    for skill in add {
        if !skills.contains(&skill) {
            skills.push(skill);
        }
    }
    json!(skills)
}

fn text<'a>(job: &'a Value, key: &str) -> &'a str {
    job[key].as_str().unwrap_or_default()
}

fn list(host: &mut impl CronHost, overview: bool, all: bool) -> Result<Vec<String>, String> {
    let request = if overview {
        json!({"action":"list"})
    } else {
        json!({"action":"list","include_disabled":all})
    };
    let result = call(host, request)?;
    let jobs = result["jobs"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let mut out = Vec::new();
    if overview {
        let rule = format!("+{}+", "-".repeat(68));
        out.extend([
            String::new(),
            rule.clone(),
            format!("|{:^68}|", "Scheduled jobs"),
            rule,
            String::new(),
            "  /cron list [--all] | add | edit | pause | resume | run | remove".into(),
            String::new(),
        ]);
    }
    if jobs.is_empty() {
        out.push("No scheduled jobs.".into());
        return Ok(out);
    }
    out.extend([
        "Current jobs".into(),
        "-".repeat(if overview { 63 } else { 80 }),
    ]);
    for job in jobs {
        let id = text(job, "job_id");
        let mut schedule = text(job, "schedule").to_owned();
        let repeat = job["repeat"]
            .as_str()
            .map(str::to_owned)
            .or_else(|| job["repeat"].as_i64().map(|n| n.to_string()))
            .unwrap_or_else(|| "?".into());
        let state = text(job, "state");
        let skills = strings(job, "skills").join(", ");
        let prompt = text(job, "prompt_preview");
        if overview {
            let paused = if state == "paused" { " | paused" } else { "" };
            out.push(format!(
                "    {:<12} | {schedule:<15} | {repeat:<8}{paused}",
                id.chars().take(12).collect::<String>()
            ));
        } else {
            if let Some(zone) = job["timezone"].as_str().filter(|s| !s.is_empty()) {
                schedule.push_str(&format!(" [{zone}]"));
            }
            out.extend([
                format!("  ID: {id}"),
                format!("  Name: {}", text(job, "name")),
                format!("  State: {state}"),
                format!("  Schedule: {schedule} | Repeat: {repeat}"),
            ]);
        }
        if !skills.is_empty() {
            out.push(format!("  Skills: {skills}"));
        }
        if overview {
            out.push(format!("      {prompt}"));
        }
        if !text(job, "next_run_at").is_empty() {
            let (label, when) = host.next_run_row(job);
            out.push(format!("  {label}: {when}"));
        } else if !overview {
            out.push("  Next run: N/A".into());
        }
        if !overview {
            out.push(format!("  Prompt: {prompt}"));
            let when = text(job, "last_run_at");
            if !when.is_empty() {
                let status = text(job, "last_status");
                let reason = match status {
                    "delivery_failed" => text(job, "last_delivery_error"),
                    "error" => text(job, "last_error"),
                    _ => "",
                };
                out.push(format!("  Last run: {when} ({status} {reason})"));
            }
        }
        out.push(String::new());
    }
    Ok(out)
}

pub fn cron_overview_lines(host: &mut impl CronHost) -> Result<Vec<String>, String> {
    list(host, true, false)
}

pub fn cron_list_lines(
    host: &mut impl CronHost,
    include_disabled: bool,
) -> Result<Vec<String>, String> {
    list(host, false, include_disabled)
}

pub fn cron_command_lines(host: &mut impl CronHost, arg: &str) -> Result<Vec<String>, String> {
    let words = split(arg)?;
    let Some((command, tail)) = words.split_first() else {
        return cron_overview_lines(host);
    };
    let opts = parse_cron_flags(tail)?;
    let pos = strings(&opts, "positionals");
    let command = command.to_lowercase();
    let action = match command.as_str() {
        "list" => return cron_list_lines(host, opts["all"] == true || pos.contains(&"-a")),
        "add" | "create" => "create",
        "edit" => "update",
        "rm" | "delete" | "remove" => "remove",
        "pause" | "resume" | "run" => command.as_str(),
        _ => return Err("unknown cron command".into()),
    };
    let id = *pos.first().ok_or("schedule or job id required")?;
    let mut request = json!({"action":action});
    if action != "create" {
        request["job_id"] = json!(id);
    }
    if matches!(action, "create" | "update") {
        for key in ["schedule", "prompt", "name", "deliver", "repeat"] {
            request[key] = opts[key].clone();
        }
        if action == "create" {
            if text(&opts, "schedule").is_empty() {
                request["schedule"] = json!(id);
            }
            if text(&opts, "prompt").is_empty() {
                request["prompt"] = json!(pos[1..].join(" "));
            }
            if !strings(&opts, "skills").is_empty() {
                request["skills"] = opts["skills"].clone();
            }
            if text(&request, "prompt").is_empty() {
                request["prompt"] = Value::Null;
                if request["skills"].is_null() {
                    return Err("prompt or skill required".into());
                }
            }
        } else {
            let existing = call(host, json!({"action":"get","job_id":id}))?;
            if !existing["job"].is_object() {
                return Err("job not found".into());
            }
            let skills = edit_skills(&opts, &existing["job"]);
            if !skills.is_null() {
                request["skills"] = skills;
            }
        }
    } else if action == "pause" {
        request["reason"] = json!("paused from /cron");
    }
    let reply = call(host, request)?;
    if action == "remove" {
        let removed = &reply["removed_job"];
        let key = removed["id"]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or(id);
        let name = text(removed, "name");
        let mut out = vec![format!("Removed {name} ({id})")];
        if note_undo_removal(host.store(), key, name).is_err() {
            out.push("Removal completed; undo notice could not be recorded.".into());
        }
        return Ok(out);
    }
    let job = if action == "create" {
        &reply
    } else {
        &reply["job"]
    };
    if action == "run" && !text(job, "execution_skipped").is_empty() {
        return Ok(vec![format!(
            "Did not run {id}: {}",
            text(job, "execution_skipped")
        )]);
    }
    let label = match action {
        "create" => "Created",
        "update" => "Updated",
        "pause" => "Paused",
        "resume" => "Resumed",
        _ => "Triggered",
    };
    let mut out = vec![format!("{label} {}", job["job_id"].as_str().unwrap_or(id))];
    if matches!(action, "create" | "update") {
        out.push(format!("  Schedule: {}", text(job, "schedule")));
        let skills = strings(job, "skills").join(", ");
        out.push(format!(
            "  Skills: {}",
            if skills.is_empty() { "none" } else { &skills }
        ));
    }
    if matches!(action, "create" | "resume") {
        out.push(format!("  Next run: {}", text(job, "next_run_at")));
    }
    if action == "run" {
        out.push(host.run_outcome(job));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quotes_and_repeat() {
        let opts =
            parse_cron_flags(&split("'* * * * *' --prompt \"a b\" --repeat 2").unwrap()).unwrap();
        assert_eq!(opts["prompt"], "a b");
        assert_eq!(opts["repeat"], 2);
        assert!(split("bad '").is_err());
        assert!(parse_cron_flags(&split("--repeat never").unwrap()).is_err());
    }

    #[test]
    fn edit_precedence_and_legacy() {
        let opts = parse_cron_flags(&split("--add-skill b --add-skill b").unwrap()).unwrap();
        assert_eq!(edit_skills(&opts, &json!({"skill":"a"})), json!(["a", "b"]));
        let opts = parse_cron_flags(&split("--skill a --clear-skills").unwrap()).unwrap();
        assert_eq!(edit_skills(&opts, &Value::Null), json!([]));
    }
}
