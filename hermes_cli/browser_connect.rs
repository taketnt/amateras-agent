use serde_json::{json, Value};
use std::collections::BTreeMap;
/// Read-only snapshots from the scoped desktop host. The router never opens browser data.
#[derive(Default)]
pub struct BrowserSnapshot {
    pub browsers: BTreeMap<String, BrowserCandidate>,
    pub detected: Option<String>,
    pub unsupported_channel: bool,
    pub running: Option<(String, String)>,
}
#[derive(Default)]
pub struct BrowserCandidate {
    pub label: String,
    pub installed: bool,
    pub data_dir: String,
    pub readable: bool,
    pub exists: bool,
    pub profiles: BTreeMap<String, String>,
    pub last_used: Option<String>,
}
fn profile_directory(s: &str) -> bool {
    (s == "Default" || s.starts_with("Profile "))
        && !s.contains(['/', '\\'])
        && !s.chars().any(char::is_control)
}
impl BrowserCandidate {
    fn profiles(&self) -> impl Iterator<Item = (&str, &str)> {
        self.profiles
            .iter()
            .filter(|(dir, _)| self.exists && self.readable && profile_directory(dir))
            .map(|(dir, name)| {
                (
                    dir.as_str(),
                    if name.trim().is_empty() {
                        dir.as_str()
                    } else {
                        name.trim()
                    },
                )
            })
    }
}
impl BrowserSnapshot {
    pub fn candidates(&self, os: &str, cfg: &Value) -> Value {
        let platform = match os {
            "linux" => "Linux",
            "darwin" => "Darwin",
            "win32" => "Windows",
            other => other,
        };
        let section = &cfg["browser"];
        let pin = |key: &str| {
            section
                .get(key)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
        };
        let browser = pin("real_profile_browser");
        let profile = pin("real_profile_pin");
        let detected = self
            .detected
            .as_deref()
            .filter(|s| !self.unsupported_channel && self.browsers.contains_key(*s));
        let mut chosen = browser.or(detected);
        let mut resolved = None;
        let mut error = None;
        let conflict = section["engine"]
            .as_str()
            .unwrap_or_default()
            .trim()
            .eq_ignore_ascii_case("lightpanda");
        if conflict {
            chosen = None;
            error = Some("The selected engine does not support real profiles.")
        } else {
            match chosen.and_then(|key| self.browsers.get(key)) {
                None => {
                    chosen = None;
                    error = Some("Choose a supported Chromium browser.")
                }
                Some(b) if !b.installed => {
                    chosen = None;
                    error = Some("Browser is not installed.")
                }
                Some(b) => {
                    let dir = profile.or(b.last_used.as_deref()).unwrap_or("Default");
                    if b.profiles().any(|(d, _)| d == dir) {
                        resolved = Some(dir)
                    } else {
                        error = Some("Browser profile missing or unreadable.")
                    }
                }
            }
            if let Some((id, dir)) = &self.running {
                chosen = Some(id);
                resolved = Some(dir)
            }
        }
        let rows=self.browsers.iter().map(|(key,b)|{
 let profiles=b.profiles().map(|(dir,name)|json!({"directory":dir,"name":name,"last_used":b.last_used.as_deref()==Some(dir)})).collect::<Vec<_>>();
 json!({"key":key,"label":b.label,"installed":b.installed,"has_profile":b.exists&&b.readable,"access_denied":b.exists&&!b.readable,"is_system_default":detected==Some(key.as_str()),"data_dir":b.data_dir,"profiles":profiles})
 }).collect::<Vec<_>>();
        json!({"supported":matches!(platform,"Linux"|"Darwin"|"Windows"),"platform":platform,"detected_default":detected,"detected_unsupported_channel":self.unsupported_channel,"resolved_browser":chosen,"resolved_profile":resolved,"pinned_browser":browser,"pinned_profile":profile,"error":error,"browsers":rows})
    }
}
