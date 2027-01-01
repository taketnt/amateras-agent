use std::collections::BTreeMap;
#[derive(Default)]
pub struct Revisions(BTreeMap<String, String>);
impl Revisions {
    pub fn mounted_api_revision(&self, plugin: &str) -> &str {
        self.0.get(plugin).map_or("", String::as_str)
    }
    pub fn remount(
        &mut self,
        plugin: &str,
        revision: &str,
        install: impl FnOnce() -> Result<(), u16>,
    ) -> Result<bool, u16> {
        if plugin.is_empty() || revision.is_empty() {
            return Err(400);
        }
        if self.mounted_api_revision(plugin) == revision {
            return Ok(false);
        }
        install()?;
        self.0.insert(plugin.into(), revision.into());
        Ok(true)
    }
}

pub const HOSTED_LOAD_TIMEOUT_SECS: f64 = 30.0;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Plugin {
        api_file ["_api_file"],
        name => "",
        source,
    }
}

crate::native::inputs::required! {
    Plugin {
        name,
    }
}
