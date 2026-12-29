//! Frozen notice API for an updater started before the compatibility layer was removed.
use serde_json::Value;
use std::collections::BTreeMap;

pub fn compat_report(_: Option<&Value>, _: bool) -> BTreeMap<String, Vec<Value>> {
    BTreeMap::new()
}

pub fn removal_in_effect(_: Option<&str>) -> bool {
    true
}

pub fn summary_lines(_: &BTreeMap<String, Vec<Value>>, _: Option<&str>) -> Vec<String> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_updater_has_no_notices() {
        for force in [false, true] {
            let report = compat_report(Some(&Value::Null), force);
            assert!(report.is_empty());
            assert!(removal_in_effect(None));
            assert!(summary_lines(&report, None).is_empty());
        }
    }
}
