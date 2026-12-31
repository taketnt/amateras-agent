//! Resolve one profile from host-provided layers. No process environment reads.
use crate::agent::secret_sources::base::{valid_name, Values};
use std::collections::BTreeMap;
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Layer {
    Launch,
    AllowAllBridge,
    SourceFill,
    ProfileDotenv,
    SecretSources,
    ManagedDotenv,
}
pub struct Snapshot(BTreeMap<String, (Layer, String)>);
impl Snapshot {
    pub fn resolve(layers: &BTreeMap<Layer, Values>, own_profile: bool) -> Self {
        let mut resolved = BTreeMap::new();
        for (&layer, values) in layers {
            if !own_profile && matches!(layer, Layer::Launch | Layer::AllowAllBridge) {
                continue;
            }
            for (name, value) in values {
                if !valid_name(name)
                    || value.contains('\0')
                    || matches!(
                        name.to_ascii_uppercase().as_str(),
                        "AMATERAS_MANAGED_DIR"
                            | "AMATERAS_HOME"
                            | "AMATERAS_INSTALL_STATE_DIR"
                            | "GATEWAY_STATUS_REPORT_URL"
                            | "AMATERAS_POOL_CLAIM_SECRET"
                    )
                {
                    continue;
                }
                if layer == Layer::AllowAllBridge && name != "GATEWAY_ALLOW_ALL_USERS" {
                    continue;
                }
                if !own_profile && super::profile_env::is_global_env(name) {
                    continue;
                }
                resolved.insert(name.clone(), (layer, value.clone()));
            }
        }
        Self(resolved)
    }
    pub fn get(&self, name: &str) -> Option<(Layer, &str)> {
        self.0
            .get(name)
            .map(|(layer, value)| (*layer, value.as_str()))
    }
}
