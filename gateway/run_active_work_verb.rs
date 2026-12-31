//! Active-work snapshots must be collected on the owning event loop.
use serde_json::{json, Value};
use std::{sync::mpsc::Receiver, time::Duration};
pub struct ProfileUnits {
    pub profile: String,
    pub namespace: String,
    pub workers: Vec<Value>,
    pub cron_count: usize,
    pub side_count: usize,
}
pub fn profile_units(profile: &ProfileUnits, units: &[Value]) -> Vec<Value> {
    let prefix = format!("{}:", profile.namespace);
    let pid = std::process::id();
    units
        .iter()
        .filter(|u| {
            u["kind"] == "chat"
                && u["session"]
                    .as_str()
                    .is_some_and(|s| s.starts_with(&prefix))
        })
        .cloned()
        .chain(profile.workers.iter().cloned())
        .chain(std::iter::repeat_n(
            json!({"kind":"cron","job_id":"?","pid":pid}),
            profile.cron_count,
        ))
        .chain(std::iter::repeat_n(
            json!({"kind":"side_agent","pid":pid}),
            profile.side_count,
        ))
        .collect()
}
pub struct WorkSnapshot {
    pub units: Vec<Value>,
    pub count: usize,
    pub profile: Option<ProfileUnits>,
}
pub fn active_work_verb(
    params: &Value,
    request: impl FnOnce(Option<&str>) -> Receiver<WorkSnapshot>,
) -> Result<Value, &'static str> {
    let profile = params["profile"].as_str().filter(|s| !s.is_empty());
    let snapshot = request(profile)
        .recv_timeout(Duration::from_secs(5))
        .map_err(|_| "active-work: the gateway loop did not answer")?;
    let pid = std::process::id();
    if let Some(name) = profile {
        let p = snapshot
            .profile
            .filter(|p| p.profile == name && !p.namespace.is_empty())
            .ok_or("unknown profile")?;
        let units = profile_units(&p, &snapshot.units);
        return Ok(
            json!({"active_agents":units.len(),"active_work":units,"profile":name,"pid":pid}),
        );
    }
    Ok(json!({"active_agents":snapshot.count,"active_work":snapshot.units,"pid":pid}))
}

crate::native::inputs::fields! {
    Params {
        profile,
    }
}
