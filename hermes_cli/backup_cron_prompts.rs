//! Restore only agent prompts lost during an update. Recheck under the cron writer lock.
use crate::{
    amateras_constants::get_amateras_home,
    cron::{job_definition::JobStore, jobs::CronStore},
};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    fs,
    path::{Component, Path},
};

const JOBS: &str = "cron/jobs.json";

fn load_jobs(path: &Path) -> Option<Vec<Value>> {
    if !path.symlink_metadata().ok()?.is_file() {
        return None;
    }
    let raw = fs::read_to_string(path).ok()?;
    let doc: Value = serde_json::from_str(raw.strip_prefix('\u{feff}').unwrap_or(&raw)).ok()?;
    match doc {
        Value::Array(rows) => Some(rows),
        Value::Object(mut fields) => match fields.remove("jobs") {
            Some(Value::Array(rows)) => Some(rows),
            None => Some(Vec::new()),
            _ => None,
        },
        _ => None,
    }
}

fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(s) => !s.is_empty(),
        Value::Object(fields) => !fields.is_empty(),
        Value::Array(rows) => !rows.is_empty(),
    }
}

fn field(job: &Value, key: &str) -> String {
    match job.get(key) {
        None => String::new(),
        Some(Value::Null) => "None".to_owned(),
        Some(Value::Bool(true)) => "True".to_owned(),
        Some(Value::Bool(false)) => "False".to_owned(),
        Some(Value::String(s)) => s.clone(),
        Some(other) => other.to_string(),
    }
}

pub fn prompt_degraded(job: &Value) -> bool {
    if !job.is_object() || truthy(&job["no_agent"]) {
        return false;
    }
    let prompt = job["prompt"].as_str().unwrap_or_default().trim();
    prompt.is_empty() || prompt == field(job, "name").trim()
}

fn snapshot_prompts(jobs: &[Value]) -> BTreeMap<String, String> {
    jobs.iter()
        .filter_map(|job| {
            let prompt = job
                .get("prompt")?
                .as_str()
                .filter(|p| !p.trim().is_empty())?;
            Some((field(job, "id"), prompt.to_owned()))
        })
        .collect()
}

fn restore(jobs: &mut [Value], prompts: &BTreeMap<String, String>, apply: bool) -> Vec<String> {
    let mut restored = Vec::new();
    for job in jobs.iter_mut().filter(|job| prompt_degraded(job)) {
        let id = field(job, "id");
        if let Some(prompt) = prompts.get(&id) {
            if apply {
                job["prompt"] = Value::String(prompt.clone());
            }
            restored.push(id);
        }
    }
    restored
}

fn under_lock(home: &Path, prompts: &BTreeMap<String, String>) -> Result<Vec<String>, String> {
    let store = CronStore::open(home)?;
    let _guard = store.lock_jobs(None)?;
    let mut jobs = store.load_jobs()?;
    let ids = restore(&mut jobs, prompts, true);
    if !ids.is_empty() {
        store.save_jobs(&jobs)?;
    }
    Ok(ids)
}

pub fn restore_cron_prompt_fields_if_degraded(
    snapshot_id: &str,
    home: Option<&Path>,
) -> Option<Value> {
    let mut parts = Path::new(snapshot_id).components();
    if !matches!(parts.next(), Some(Component::Normal(_)))
        || parts.next().is_some()
        || snapshot_id.contains(['/', '\\'])
    {
        return None;
    }
    let home = match home {
        Some(path) => path.to_owned(),
        None => get_amateras_home().ok()?,
    };
    let snapshots = home.join("state-snapshots");
    let snap = snapshots.join(snapshot_id);
    if snapshots.is_symlink()
        || snap.is_symlink()
        || snap.join("cron").is_symlink()
        || home.join("cron").is_symlink()
    {
        return None;
    }
    let prompts = snapshot_prompts(&load_jobs(&snap.join(JOBS))?);
    let mut live = load_jobs(&home.join(JOBS))?;
    if restore(&mut live, &prompts, false).is_empty() {
        return None;
    }
    let ids = under_lock(&home, &prompts).ok()?;
    (!ids.is_empty()).then(|| {
        json!({
            "restored": true, "prompts": ids.len(), "job_ids": ids, "snapshot_id": snapshot_id
        })
    })
}

fn profile_id(name: &str) -> bool {
    let valid = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit();
    name.len() <= 64
        && name.bytes().next().is_some_and(valid)
        && name.bytes().all(|b| valid(b) || b == b'_' || b == b'-')
}

/// Resolve only siblings selected by the update's snapshot map, excluding the invoking profile.
pub fn restore_cron_prompt_fields_all_profiles(
    profile_snapshots: &BTreeMap<String, String>,
    default_home: &Path,
    invoking_home: &Path,
) -> Vec<Value> {
    let mut restored = Vec::new();
    let Ok(invoking) = invoking_home.canonicalize() else {
        return restored;
    };
    for (name, snapshot) in profile_snapshots {
        let home = if name == "default" {
            default_home.to_owned()
        } else if profile_id(name) {
            default_home.join("profiles").join(name)
        } else {
            continue;
        };
        if !home.is_dir() || !home.canonicalize().is_ok_and(|p| p != invoking) {
            continue;
        }
        if let Some(mut result) = restore_cron_prompt_fields_if_degraded(snapshot, Some(&home)) {
            result["profile"] = Value::String(name.clone());
            restored.push(result);
        }
    }
    restored
}

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        jobs => [],
    }
    Job {
        id => "",
        name => "",
        no_agent,
        prompt,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Doc {
        jobs => [],
    }
}

crate::native::inputs::assign! {
    Job {
        set_prompt ["prompt"],
    }
    Result {
        set_profile ["profile"],
    }
}

crate::native::inputs::checks! {
    Job {
        has_no_agent ["no_agent"] truthy,
    }
}

crate::native::inputs::normalized! {
    Job {
        name_strip ["name"] trim true false => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_degraded_agent_fields_with_snapshot_matches_are_replaced() {
        let mut jobs = vec![
            json!({"id":"a","name":"job","prompt":" job ","schedule":"keep"}),
            json!({"id":"b","no_agent":true}),
            json!({"id":"c","prompt":"edited"}),
            json!({"id":"d","prompt":null}),
            json!({"id":"e"}),
        ];
        let prompts = snapshot_prompts(&[
            json!({"id":"a","prompt":"original"}),
            json!({"id":"b","prompt":"skip"}),
            json!({"id":"c","prompt":"skip"}),
            json!({"id":"d","prompt":"   "}),
        ]);
        assert_eq!(restore(&mut jobs, &prompts, false), vec!["a"]);
        assert_eq!(jobs[0]["prompt"], " job ");
        assert_eq!(restore(&mut jobs, &prompts, true), vec!["a"]);
        assert_eq!(jobs[0]["prompt"], "original");
        assert_eq!(jobs[0]["schedule"], "keep");
    }

    #[test]
    fn sibling_restore_uses_its_own_snapshot_and_preserves_new_edits() -> std::io::Result<()> {
        let root =
            std::env::temp_dir().join(format!("amateras-cron-repair-{}", std::process::id()));
        fs::create_dir(&root)?;
        let home = root.join("profiles/worker");
        let snap = home.join("state-snapshots/a");
        fs::create_dir_all(snap.join("cron"))?;
        fs::create_dir_all(home.join("cron"))?;
        fs::write(
            snap.join(JOBS),
            "\u{feff}[{\"id\":\"1\",\"prompt\":\"before\"}]",
        )?;
        let live = home.join(JOBS);
        fs::write(&live, r#"{"jobs":[{"id":"1","name":"x","prompt":"x"}]}"#)?;
        let map = BTreeMap::from([("worker".to_owned(), "a".to_owned())]);
        let result = restore_cron_prompt_fields_all_profiles(&map, &root, &root);
        assert_eq!(result[0]["profile"], "worker");
        assert_eq!(load_jobs(&live).unwrap()[0]["prompt"], "before");
        let prompts = snapshot_prompts(&load_jobs(&snap.join(JOBS)).unwrap());
        fs::write(&live, r#"{"jobs":[{"id":"1","prompt":"edited"}]}"#)?;
        assert!(under_lock(&home, &prompts).unwrap().is_empty());
        assert_eq!(load_jobs(&live).unwrap()[0]["prompt"], "edited");
        assert!(restore_cron_prompt_fields_if_degraded("../x", Some(&home)).is_none());
        fs::remove_dir_all(root)
    }
}
