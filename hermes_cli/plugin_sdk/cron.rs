//! The profile host must recheck ownership atomically with every job change.
use super::services::{bind_services, HostPolicy, Service, Services};
use serde_json::{json, Value};
use std::path::Path;
use std::sync::Mutex;

pub const OWNER: &str = "owner_plugin";
static NAMING: Mutex<()> = Mutex::new(());
type Result<T> = std::result::Result<T, &'static str>;

fn record(job: &Value, dir: &Path) -> Result<Value> {
    let id = job["id"].as_str().ok_or("missing job id")?;
    if id.is_empty() || id.contains(['/', '\\', ':', '\0']) || matches!(id, "." | "..") {
        return Err("invalid job id");
    }
    let text = |key: &str| job[key].as_str().unwrap_or_default();
    let skills: Vec<_> = job["skills"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let deliver = text("deliver");
    Ok(json!({
        "id":id, "name":text("name"), "prompt":text("prompt"),
        "schedule":text("schedule_display"), "skills":skills,
        "deliver":if deliver.is_empty() { "local" } else { deliver },
        "state":text("state"), "next_run_at":job["next_run_at"],
        "last_run_at":job["last_run_at"], "last_status":job["last_status"],
        "timezone":job["timezone"], "output_dir":dir.join(id).to_string_lossy(),
        "paused_reason":job["paused_reason"],
    }))
}

fn check(reply: &Value) -> Result<()> {
    if !reply.is_object() {
        Err("unexpected cron reply")
    } else if reply["success"] == false || reply.get("error").is_some() {
        if reply["job_saved"] == true {
            Err("job saved but scheduler registration failed")
        } else {
            Err("cron change refused")
        }
    } else {
        Ok(())
    }
}

fn options(value: &Value, create: bool) -> Result<Value> {
    let mut fields = value.as_object().ok_or("expected job fields")?.clone();
    for (key, v) in &fields {
        let valid = match key.as_str() {
            "schedule" | "name" | "prompt" | "deliver" => v.is_string(),
            "timezone" | "paused_reason" if create => v.is_string(),
            "paused" if create => v.is_boolean(),
            "repeat" => v.is_i64(),
            "skills" | "enabled_toolsets" if create || key == "skills" => {
                v.as_array().is_some_and(|a| a.iter().all(Value::is_string))
            }
            _ => return Err("unknown job field"),
        };
        if !valid && !v.is_null() {
            return Err("invalid job field");
        }
    }
    if create {
        for key in ["schedule", "prompt"] {
            if !fields.get(key).is_some_and(Value::is_string) {
                return Err("schedule and prompt required");
            }
        }
        fields.entry("skills").or_insert(json!([]));
        fields.entry("paused").or_insert(json!(false));
    }
    Ok(Value::Object(fields))
}

pub struct HostCron<'a> {
    services: Services<'a>,
    owner: &'a str,
    output: &'a Path,
}

impl<'a> HostCron<'a> {
    pub fn bind(
        host: &'a dyn HostPolicy,
        plugin: &'a str,
        generation: u64,
        output: &'a Path,
    ) -> Result<Self> {
        Ok(Self {
            services: bind_services(host, plugin, generation)?,
            owner: plugin,
            output,
        })
    }

    fn call(&self, op: &str, mut args: Value) -> Result<Value> {
        args["op"] = json!(op);
        args[OWNER] = json!(self.owner);
        self.services.invoke(Service::Cron, &args)
    }

    pub fn get(&self, id: &str) -> Result<Option<Value>> {
        let row = self.call("get", json!({"job_id":id}))?;
        if row[OWNER] != self.owner || row["id"] != id {
            return Ok(None);
        }
        record(&row, self.output).map(Some)
    }

    fn owned(&self, id: &str) -> Result<Value> {
        self.get(id)?.ok_or("no such owned job")
    }

    fn rows(&self) -> Result<Vec<Value>> {
        let rows = self.call("list", json!({"include_disabled":true}))?;
        Ok(rows
            .as_array()
            .ok_or("expected jobs")?
            .iter()
            .filter(|row| row[OWNER] == self.owner)
            .cloned()
            .collect())
    }

    pub fn list_jobs(&self) -> Result<Vec<Value>> {
        self.rows()?
            .iter()
            .map(|r| record(r, self.output))
            .collect()
    }

    pub fn scheduling_allowed(&self) -> Result<bool> {
        self.call("context", json!({}))?["scheduling_allowed"]
            .as_bool()
            .ok_or("missing cron policy")
    }

    fn require_scheduling(&self) -> Result<()> {
        let ctx = self.call("context", json!({}))?;
        if ctx["cron_execution"] == false || ctx["scheduling_allowed"] == true {
            Ok(())
        } else {
            Err("scheduled runs may not create jobs")
        }
    }

    pub fn create(&self, fields: &Value) -> Result<Value> {
        self.require_scheduling()?;
        let reply = self.call("create", options(fields, true)?)?;
        check(&reply)?;
        self.owned(reply["job_id"].as_str().ok_or("missing job id")?)
    }

    pub fn ensure_named(&self, name: &str, fields: &Value) -> Result<Value> {
        if name.trim() != name || name.is_empty() {
            return Err("expected nonempty trimmed name");
        }
        self.require_scheduling()?;
        let _guard = NAMING.lock().map_err(|_| "cron lock poisoned")?;
        let mut found = self.rows()?.into_iter().filter(|r| r["name"] == name);
        if let Some(row) = found.next() {
            if found.next().is_some() {
                return Err("ambiguous job name");
            }
            let job = record(&row, self.output)?;
            if row["enabled"] != false {
                check(&self.call("register", json!({"job_id":job["id"]}))?)?;
            }
            return Ok(job);
        }
        let mut input = options(fields, true)?;
        input["name"] = json!(name);
        self.create(&input)
    }

    pub fn preview_next_run(
        &self,
        schedule: &str,
        timezone: Option<&str>,
    ) -> Result<Option<String>> {
        let args = json!({"schedule":schedule,"timezone":timezone});
        let v = self.call("preview_next_run", args)?;
        if v.is_null() {
            Ok(None)
        } else {
            v.as_str().map(|s| Some(s.to_owned())).ok_or("invalid date")
        }
    }

    pub fn delivery_platforms(&self, id: Option<&str>) -> Result<Option<Vec<String>>> {
        if let Some(id) = id {
            self.owned(id)?;
        } else if self.call("context", json!({}))?["cron_execution"] != true {
            return Ok(None);
        }
        let v = self.call("delivery_platforms", json!({"job_id":id}))?;
        serde_json::from_value(v).map_err(|_| "invalid delivery platforms")
    }

    fn change(&self, op: &str, id: &str, mut args: Value) -> Result<()> {
        self.owned(id)?;
        args["job_id"] = json!(id);
        check(&self.call(op, args)?)
    }

    pub fn update(&self, id: &str, fields: &Value) -> Result<Value> {
        self.change("update", id, options(fields, false)?)?;
        self.owned(id)
    }

    pub fn pause(&self, id: &str, reason: Option<&str>) -> Result<Value> {
        self.change("pause", id, json!({"reason":reason}))?;
        self.owned(id)
    }

    pub fn resume(&self, id: &str) -> Result<Value> {
        self.change("resume", id, json!({}))?;
        self.owned(id)
    }

    pub fn remove(&self, id: &str) -> Result<()> {
        self.change("remove", id, json!({}))
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Job {
        deliver || "local",
        enabled => true,
        last_run_at,
        last_status,
        next_run_at,
        paused_reason,
        prompt || "",
        schedule_display || "",
        skills,
        state || "",
        timezone,
    }
    Reply {
        error || "The cron change was refused",
        job_id,
        job_saved,
        success,
    }
    Row {
        skills,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Reply {
        error ["error"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Job {
        name,
    }
}

crate::native::inputs::checks! {
    Reply {
        success_is_false ["success"] eq => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ownership_and_path_are_not_job_options() {
        assert!(options(&json!({"owner_plugin":"another"}), false).is_err());
        assert!(record(&json!({"id":"../x"}), Path::new("out")).is_err());
        let row = record(&json!({"id":"one"}), Path::new("out")).unwrap();
        assert_eq!(row["deliver"], "local");
        assert!(check(&json!({"error":"failed","job_saved":true})).is_err());
    }
}
