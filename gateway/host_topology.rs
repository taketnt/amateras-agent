//! Prefer a verified live gateway process to the legacy served-profile roster.
use std::path::PathBuf;
pub struct HostGatewayTopology {
    pub pid: u32,
    pub profiles: Vec<String>,
    pub source: &'static str,
    pub home: Option<PathBuf>,
}
impl HostGatewayTopology {
    pub fn serves(&self, name: &str, normalize: impl Fn(&str) -> String) -> bool {
        if name.is_empty() {
            return false;
        }
        let wanted = normalize(name);
        !wanted.is_empty() && self.profiles.iter().any(|p| normalize(p) == wanted)
    }
    pub fn describe(&self) -> String {
        let roster = if self.profiles.is_empty() {
            "an unknown profile set".into()
        } else {
            self.profiles.join(", ")
        };
        format!(
            "the host gateway (PID {}) serving profiles {roster}",
            self.pid
        )
    }
}
pub struct HostRecord {
    pub pid: u32,
    pub created_at: Option<f64>,
    pub profiles: Vec<String>,
    pub home: PathBuf,
}
pub trait HostLookup {
    fn record(&self) -> Option<HostRecord>;
    fn live_owner(&self, record: &HostRecord) -> bool;
    fn same_tenant(&self, record: &HostRecord) -> bool;
    fn live_default(&self) -> Option<(u32, Vec<String>)>;
    fn normalize(&self, profile: &str) -> String;
    fn active_profile(&self) -> String;
}
pub fn host_gateway_topology(host: &impl HostLookup) -> Option<HostGatewayTopology> {
    if let Some(record) = host.record().filter(|r| {
        r.pid != 0 && r.created_at.is_some() && host.live_owner(r) && host.same_tenant(r)
    }) {
        return Some(HostGatewayTopology {
            pid: record.pid,
            profiles: record.profiles,
            home: Some(record.home),
            source: "host_record",
        });
    }
    let (pid, served) = host.live_default().filter(|(pid, _)| *pid != 0)?;
    let mut profiles = vec!["default".into()];
    profiles.extend(
        served
            .into_iter()
            .filter(|name| host.normalize(name) != "default"),
    );
    Some(HostGatewayTopology {
        pid,
        profiles,
        source: "served_record",
        home: None,
    })
}
pub fn host_gateway_serving(
    host: &impl HostLookup,
    profile: Option<&str>,
) -> Option<HostGatewayTopology> {
    let topology = host_gateway_topology(host)?;
    let name = profile
        .map(str::to_owned)
        .unwrap_or_else(|| host.active_profile());
    topology
        .serves(&name, |s| host.normalize(s))
        .then_some(topology)
}
