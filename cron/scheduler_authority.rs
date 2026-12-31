//! Durable admission identity and recovery for scheduled execution.
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    time::Duration,
};

pub fn job_executes_in_gateway(job: &Value) -> bool {
    !super::jobs_normalize::truthy(&job["no_agent"])
}
pub fn external_worker_is_restart_safe(job: &Value, mode: &str) -> bool {
    mode == "scoped" && !job_executes_in_gateway(job)
}
pub fn external_worker_work_label(job: &Value) -> &'static str {
    if job_executes_in_gateway(job) {
        "gateway (a restart ends this fire)"
    } else {
        "worker"
    }
}

fn ascii_string(text: &str) -> String {
    let encoded = json!(text).to_string();
    let mut result = String::new();
    for c in encoded.chars() {
        if c as u32 <= 126 {
            result.push(c);
        } else {
            for u in c.encode_utf16(&mut [0; 2]).iter() {
                result.push_str(&format!("\\u{u:04x}"));
            }
        }
    }
    result
}
pub fn journal_path(home: &Path, job_id: &str, request_id: &str) -> PathBuf {
    let encoded = format!("[{}, {}]", ascii_string(job_id), ascii_string(request_id));
    let key = Sha256::digest(encoded.as_bytes());
    home.join("cron")
        .join("admissions")
        .join(format!("{key:x}.json"))
}

pub fn replayable_completions(home: &Path, job_id: &str, ids: &[String]) -> Vec<String> {
    ids.iter()
        .filter(|id| journal_path(home, job_id, id).is_file())
        .cloned()
        .collect()
}

pub fn read_record(path: &Path) -> io::Result<Value> {
    if !path.symlink_metadata()?.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid journal",
        ));
    }
    let data = fs::read_to_string(path)?;
    serde_json::from_str(data.trim_start_matches('\u{feff}')).map_err(io::Error::other)
}

fn save(path: &Path, record: &Value) -> io::Result<()> {
    let directory = path
        .parent()
        .ok_or_else(|| io::Error::other("invalid journal path"))?;
    fs::create_dir_all(directory)?;
    if !directory.symlink_metadata()?.is_dir() {
        return Err(io::Error::other("invalid admission directory"));
    }
    let temp = path.with_extension("pending");
    let mut opts = OpenOptions::new();
    opts.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = opts.open(&temp)?;
    let result = (|| {
        file.write_all(record.to_string().as_bytes())?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temp, path)?;
        #[cfg(unix)]
        fs::File::open(directory)?.sync_all()?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

pub fn pause_identity(job: &Value) -> Value {
    json!({"paused_at":job["paused_at"],"reason":job["paused_reason"]})
}
pub fn may_lift_pause(job: &Value, saved: &Value) -> bool {
    job["state"] == "paused" && saved.is_object() && &pause_identity(job) == saved
}
pub fn record_pause(path: &Path, job: &Value) -> io::Result<()> {
    let mut record = read_record(path)?;
    let obj = record
        .as_object_mut()
        .ok_or_else(|| io::Error::other("invalid journal"))?;
    obj.insert("pause_recorded".into(), pause_identity(job));
    save(path, &record)
}

#[derive(Debug)]
pub enum AdmissionError {
    MissingIdentity,
    IdentityConflict,
    Journal(io::Error),
    Unknown(String),
}

pub trait Authority {
    fn call(&mut self, operation: &str, payload: &Value) -> Result<Value, String>;
    fn cancel_requested(&self) -> bool {
        false
    }
    fn touch_progress(&mut self, _id: &str) {}
    fn wait(&self, delay: Duration) {
        std::thread::sleep(delay);
    }
}

/// The caller assigns a stable execution_id before entering. Existing
/// receipts resume polling. An uncertain submission is recovered by identity.
pub fn run_canonical_job(
    home: &Path,
    job: &mut Value,
    extra: Option<&str>,
    prepared: Option<&Value>,
    owner: &mut dyn Authority,
) -> Result<Value, AdmissionError> {
    let id = job["id"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or(AdmissionError::MissingIdentity)?;
    let request = job["execution_id"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or(AdmissionError::MissingIdentity)?
        .to_owned();
    let params = json!({"job_id":id, "request_id":request, "extra_prompt":extra});
    let path = journal_path(home, id, &request);
    let mut record = match read_record(&path) {
        Ok(v) if v["params"] == params => v,
        Ok(_) => return Err(AdmissionError::IdentityConflict),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            let v = json!({"params":params,"receipt":null,"prepared":prepared});
            save(&path, &v).map_err(AdmissionError::Journal)?;
            v
        }
        Err(e) => return Err(AdmissionError::Journal(e)),
    };
    if record["receipt"].is_null() {
        let receipt = match owner.call("submit", &params) {
            Ok(receipt) => receipt,
            Err(reason) => {
                let state = owner
                    .call("recover", &params)
                    .map_err(AdmissionError::Unknown)?;
                if !matches!(
                    state["status"].as_str(),
                    Some("queued" | "started" | "terminal")
                ) {
                    return Err(AdmissionError::Unknown(reason));
                }
                json!({"session_id":state["session_id"],"admission_id":state["admission_id"]})
            }
        };
        if !receipt.is_object() {
            return Err(AdmissionError::Unknown("missing receipt".into()));
        }
        record["receipt"] = receipt;
        save(&path, &record).map_err(AdmissionError::Journal)?;
    }
    let receipt = &record["receipt"];
    if !receipt["admission_id"].is_string() || !receipt["session_id"].is_string() {
        return Err(AdmissionError::Unknown("invalid receipt".into()));
    }
    let mut delay = Duration::from_millis(100);
    let mut progress = Value::Null;
    loop {
        if owner.cancel_requested() {
            owner
                .call("cancel", receipt)
                .map_err(AdmissionError::Unknown)?;
        }
        let state = owner
            .call("status", receipt)
            .map_err(AdmissionError::Unknown)?;
        if !state["progress_at"].is_null() && state["progress_at"] != progress {
            progress = state["progress_at"].clone();
            owner.touch_progress(&request);
        }
        match state["status"].as_str() {
            Some("terminal") => {
                if let (Some(j), Some(flags)) =
                    (job.as_object_mut(), state["job_flags"].as_object())
                {
                    j.extend(flags.clone());
                }
                job["_run_session_id"] = receipt["session_id"].clone();
                return Ok(state["result"].clone());
            }
            Some("queued" | "started") => {
                owner.wait(delay);
                delay = (delay * 2).min(Duration::from_secs(2));
            }
            _ => return Err(AdmissionError::Unknown("unknown_execution".into())),
        }
    }
}

crate::native::failure::named! {
    CronExecutionUnknown: ["RuntimeError", "Exception"],
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cannot_lift_a_new_pause() {
        let mut job = json!({"state":"paused","paused_at":1,"paused_reason":"unknown"});
        let saved = pause_identity(&job);
        assert!(may_lift_pause(&job, &saved));
        job["paused_at"] = json!(2);
        assert!(!may_lift_pause(&job, &saved));
        assert!(!external_worker_is_restart_safe(&job, "scoped"));
    }
}
