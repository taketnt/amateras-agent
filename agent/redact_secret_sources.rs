use serde_json::Value;
use std::collections::BTreeSet;
pub fn exact_forms(values: &Value) -> Vec<String> {
    let mut all = BTreeSet::new();
    for (name, value) in values.as_object().into_iter().flatten() {
        let Some(text) = value
            .as_str()
            .map(str::trim)
            .filter(|s| s.chars().count() >= 8)
        else {
            continue;
        };
        if !(super::credential_persistence::secret_key(name)
            || super::redaction::field_dumps::secret_key(name)
            || text.contains("-----BEGIN "))
        {
            continue;
        }
        all.insert(text.to_owned());
        let escaped = json_string(text);
        if escaped != text {
            all.insert(escaped);
        }
        for line in text.lines().map(str::trim).filter(|v| {
            v.len() >= 16
                && v.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"+/=".contains(&b))
        }) {
            all.insert(line.into());
        }
    }
    let mut out: Vec<_> = all.into_iter().collect();
    out.sort_by_key(|s| std::cmp::Reverse(s.len()));
    out
}
fn json_string(text: &str) -> String {
    let value = Value::String(text.into()).to_string();
    value[1..value.len() - 1].into()
}

crate::native::records::record! {
    pub struct Applied {
        values: std::collections::BTreeMap<String, String>,
        min_chars: i64,
    }
}
