//! Stable scheduling entry points for explicitly bound plugin profiles.
use super::jobs_normalize::truthy;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq)]
pub enum PluginError {
    Invalid(String),
    MissingHome(PathBuf),
    AmbiguousJobReference { name: String, matches: Vec<Value> },
    SchedulerRegistration { job: Box<Value>, reason: String },
    Store(String),
}
impl From<String> for PluginError {
    fn from(e: String) -> Self {
        Self::Store(e)
    }
}

/// Scopes restore profile state on drop. Config-only scopes must not hydrate secrets.
pub trait PluginRuntime {
    type Scope<'a>
    where
        Self: 'a;
    fn expand_home(&self, path: &Path) -> PathBuf;
    fn bind(&self, home: Option<&Path>, config_only: bool) -> Result<Self::Scope<'_>, String>;
    fn normalized_jobs(&self) -> Result<Vec<Value>, String>;
    fn register(&self, job: &Value) -> Result<(), String>;
    fn create_registered(&self, spec: Value) -> Result<Value, PluginError>;
    fn current_job(&self) -> Option<Value>;
    fn job(&self, id: &str) -> Result<Option<Value>, String>;
    fn targets(&self, job: &Value) -> Result<Vec<Value>, String>;
    fn frozen_worker_home(&self) -> Option<PathBuf>;
    fn effective_config(&self) -> Result<Option<Value>, String>;
}

pub struct NamedJob<'a> {
    pub name: &'a str,
    pub prompt: &'a str,
    pub schedule: &'a str,
    pub repeat: Option<i64>,
    pub deliver: Option<&'a str>,
    pub enabled_toolsets: Option<&'a [String]>,
}

pub fn ensure_named_job(
    runtime: &impl PluginRuntime,
    request: NamedJob<'_>,
    home: Option<&Path>,
) -> Result<Value, PluginError> {
    let name = request.name;
    if name.is_empty() || name.trim() != name {
        return Err(PluginError::Invalid("invalid job name".into()));
    }
    let home = home.map(|p| runtime.expand_home(p));
    if let Some(path) = home.as_ref().filter(|p| !p.is_dir()) {
        return Err(PluginError::MissingHome(path.clone()));
    }
    let _scope = runtime.bind(home.as_deref(), false)?;
    let mut matches: Vec<_> = runtime
        .normalized_jobs()?
        .into_iter()
        .filter(|j| j["name"] == name)
        .collect();
    if matches.len() > 1 {
        return Err(PluginError::AmbiguousJobReference {
            name: name.into(),
            matches,
        });
    }
    if let Some(job) = matches.pop() {
        if job.get("enabled").is_none_or(truthy) {
            if let Err(reason) = runtime.register(&job) {
                return Err(PluginError::SchedulerRegistration {
                    job: Box::new(job),
                    reason,
                });
            }
        }
        return Ok(job);
    }
    runtime.create_registered(json!({"name":name,"prompt":request.prompt,"schedule":request.schedule,
        "repeat":request.repeat,"deliver":request.deliver,"enabled_toolsets":request.enabled_toolsets}))
}

pub fn delivery_platforms(
    runtime: &impl PluginRuntime,
    job_id: Option<&str>,
    home: Option<&Path>,
) -> Result<Option<Vec<String>>, PluginError> {
    if home.is_some() && job_id.is_none() {
        return Err(PluginError::Invalid(
            "job_id is required when home is specified".into(),
        ));
    }
    let home = home.map(|p| runtime.expand_home(p));
    if home.as_ref().is_some_and(|p| !p.is_dir()) {
        return Ok(None);
    }
    let firing = if job_id.is_none() {
        runtime.current_job()
    } else {
        None
    };
    if job_id.is_none() && firing.is_none() {
        return Ok(None);
    }
    let _scope = runtime.bind(home.as_deref(), false)?;
    let job = match job_id {
        Some(id) => runtime.job(id)?,
        None => firing,
    };
    let Some(job) = job else { return Ok(None) };
    let mut platforms = Vec::new();
    for target in runtime.targets(&job)? {
        let platform = target["platform"]
            .as_str()
            .ok_or_else(|| PluginError::Invalid("missing delivery platform".into()))?
            .to_lowercase();
        if !platforms.contains(&platform) {
            platforms.push(platform)
        }
    }
    Ok(Some(platforms))
}

pub fn agent_scheduling_allowed(runtime: &impl PluginRuntime, home: Option<&Path>) -> bool {
    let home = home.map(|p| runtime.expand_home(p));
    if let Some(path) = &home {
        if !path.is_dir() {
            return false;
        }
        if let Some(frozen) = runtime.frozen_worker_home() {
            match (path.canonicalize(), frozen.canonicalize()) {
                (Ok(a), Ok(b)) if a == b => {}
                _ => return false,
            }
        }
    }
    let Ok(_scope) = runtime.bind(home.as_deref(), true) else {
        return false;
    };
    let Ok(Some(cfg)) = runtime.effective_config() else {
        return false;
    };
    cfg["cron"]["allow_agent_scheduling"] == true
}

crate::hermes_cli::config::readers! {
    Cfg {
        cron,
    }
    CronCfg {
        allow_agent_scheduling,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Job {
        enabled => true,
        name,
    }
}

crate::native::inputs::required! {
    Target {
        platform,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cfg {
        cron,
    }
    CronCfg {
        allow_agent_scheduling,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Runtime;
    impl PluginRuntime for Runtime {
        type Scope<'a> = ();
        fn expand_home(&self, p: &Path) -> PathBuf {
            p.to_owned()
        }
        fn bind(&self, _: Option<&Path>, _: bool) -> Result<(), String> {
            Ok(())
        }
        fn normalized_jobs(&self) -> Result<Vec<Value>, String> {
            Ok(vec![json!({"name":"x","enabled":false})])
        }
        fn register(&self, _: &Value) -> Result<(), String> {
            panic!()
        }
        fn create_registered(&self, _: Value) -> Result<Value, PluginError> {
            panic!()
        }
        fn current_job(&self) -> Option<Value> {
            Some(json!({}))
        }
        fn job(&self, _: &str) -> Result<Option<Value>, String> {
            Ok(None)
        }
        fn targets(&self, _: &Value) -> Result<Vec<Value>, String> {
            Ok(vec![
                json!({"platform":"Slack"}),
                json!({"platform":"slack"}),
            ])
        }
        fn frozen_worker_home(&self) -> Option<PathBuf> {
            None
        }
        fn effective_config(&self) -> Result<Option<Value>, String> {
            Err("unavailable".into())
        }
    }
    #[test]
    fn disabled_job_stays_disabled_and_config_errors_refuse() {
        let req = NamedJob {
            name: "x",
            prompt: "a",
            schedule: "every 30m",
            repeat: None,
            deliver: None,
            enabled_toolsets: None,
        };
        assert_eq!(
            ensure_named_job(&Runtime, req, None).unwrap()["enabled"],
            false
        );
        assert!(!agent_scheduling_allowed(&Runtime, None));
        assert_eq!(
            delivery_platforms(&Runtime, None, None).unwrap(),
            Some(vec!["slack".to_owned()])
        );
    }
}
