use serde_json::{json, Value};
pub trait ProviderBase: Send + Sync {
    fn name(&self) -> &str;
    fn display_name(&self) -> String {
        self.name().to_owned()
    }
    fn get_setup_schema(&self) -> Value {
        json!({"name":self.display_name(),"badge":"","tag":"","env_vars":[]})
    }
}
pub fn catalog_title(name: &str) -> String {
    let mut start = true;
    let mut out = String::new();
    for c in name.chars() {
        if start {
            out.extend(c.to_uppercase())
        } else {
            out.extend(c.to_lowercase())
        }
        start = !c.is_alphabetic();
    }
    out
}
impl<T: CatalogProviderBase + ?Sized> ProviderBase for T {
    fn name(&self) -> &str {
        self.catalog_name()
    }
    fn display_name(&self) -> String {
        self.catalog_display_name()
    }
}
pub trait CatalogProviderBase: Send + Sync {
    fn catalog_name(&self) -> &str;
    fn catalog_display_name(&self) -> String {
        catalog_title(self.catalog_name())
    }
    fn is_available(&self) -> bool {
        true
    }
    fn list_models(&self) -> Vec<Value> {
        Vec::new()
    }
    fn default_model(&self) -> Option<String> {
        self.list_models().first()?["id"]
            .as_str()
            .map(str::to_owned)
    }
}
