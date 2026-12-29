use std::collections::BTreeSet;
pub fn backend_label(stamped: Option<&str>, class: &str) -> String {
    if let Some(s) = stamped.map(str::trim).filter(|s| !s.is_empty()) {
        return s.to_owned();
    }
    let name = class
        .strip_suffix("Environment")
        .filter(|s| !s.is_empty())
        .unwrap_or(class);
    let mut lower = false;
    let mut label = String::new();
    for c in name.chars() {
        if lower && c.is_ascii_uppercase() {
            label.push('_');
        }
        label.push(c.to_ascii_lowercase());
        lower = c.is_ascii_lowercase() || c.is_ascii_digit();
    }
    label
}
#[derive(Default)]
pub struct BackendNotices(BTreeSet<String>);
impl BackendNotices {
    pub fn first_remote_notice(&mut self, class: &str, local: bool, requested: bool) -> bool {
        requested && !local && self.0.insert(class.to_owned())
    }
}
