use serde_json::{json, Value};
#[derive(Default)]
pub struct ComputerSnapshot {
    pub installed: bool,
    pub version: Option<String>,
    pub doctor: Option<bool>,
    pub checks: Vec<Value>,
    pub accessibility: Option<bool>,
    pub screen_recording: Option<bool>,
    pub screen_recording_capturable: Option<bool>,
    pub source: Option<String>,
    pub error: Option<String>,
    /// The host resolved a non-default driver. Its own availability replaces OS probes.
    pub alternate: bool,
}
impl ComputerSnapshot {
    pub fn status(&self, os: &str) -> Value {
        let mac = os == "darwin" && !self.alternate;
        let permissions = mac && self.installed;
        let ready = if !self.installed || self.error.is_some() {
            None
        } else if mac {
            Some(self.accessibility == Some(true) && self.screen_recording == Some(true))
        } else {
            self.doctor
        };
        let checks = if self.installed && !self.alternate {
            self.checks.as_slice()
        } else {
            &[]
        };
        json!({"platform":os,"platform_supported":self.alternate||matches!(os,"darwin"|"linux"|"win32"),
 "installed":self.installed,"version":self.version.as_ref().filter(|_|self.installed),"ready":ready,
 "can_grant":mac,"checks":checks,"source":self.source.as_ref().filter(|_|permissions),"error":self.error,
 "accessibility":self.accessibility.filter(|_|permissions),"screen_recording":self.screen_recording.filter(|_|permissions),
 "screen_recording_capturable":self.screen_recording_capturable.filter(|_|permissions)})
    }
}
