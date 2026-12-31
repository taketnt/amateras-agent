use super::core::{CheckState, LookupContext, Observation, Resolution};
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Effort {
    Local,
    Network,
    Diagnostic,
}
pub struct Inspection {
    pub version: Observation<String>,
    pub signer: Observation<String>,
}
impl Inspection {
    pub fn ok(&self) -> bool {
        self.version.state != CheckState::Error && self.signer.state != CheckState::Error
    }
}
pub struct Probe {
    pub running: Observation<bool>,
    pub answering: Observation<bool>,
    pub endpoint: Observation<String>,
}
pub trait Resolver {
    fn name(&self) -> &str;
    fn locate(&self, ctx: &LookupContext) -> Resolution;
    fn inspect(&self, res: &Resolution, ctx: &LookupContext) -> Inspection;
}
pub trait Probeable: Resolver {
    fn probe(&self, res: &Resolution, effort: Effort, deadline_s: f64) -> Probe;
}

crate::native::records::labels! {
    Effort {
        Local => "local",
        Network => "network",
        Diagnostic => "diagnostic",
    }
}
