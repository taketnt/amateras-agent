use std::collections::BTreeSet;
pub type Requirements = BTreeSet<String>;
#[derive(Default, Clone)]
pub struct SessionDataUse(Requirements);
impl SessionDataUse {
    pub fn bind_session_data_use(
        &mut self,
        requires: impl IntoIterator<Item = String>,
    ) -> &mut Self {
        self.0.extend(requires);
        self
    }
    pub fn session_data_use(&self) -> &Requirements {
        &self.0
    }
    pub fn collect_data_use(&mut self) -> DataUse<'_> {
        DataUse {
            session: self,
            local: Requirements::new(),
        }
    }
}
pub struct DataUse<'a> {
    session: &'a mut SessionDataUse,
    local: Requirements,
}
impl DataUse<'_> {
    pub fn record_data_use(&mut self, requires: impl IntoIterator<Item = String>) {
        for name in requires {
            self.session.0.insert(name.clone());
            self.local.insert(name);
        }
    }
    pub fn snapshot(&self) -> Requirements {
        self.local.clone()
    }
}
