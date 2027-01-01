use serde_json::Value;
use std::collections::BTreeMap;
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SkillMeta {
    pub name: String,
    pub identifier: String,
    pub source: String,
    pub description: String,
    pub tags: Vec<String>,
}
impl SkillMeta {
    pub fn from_row(source: &str, row: &Value) -> Option<Self> {
        let name = row["name"].as_str()?.trim();
        let id = row["identifier"].as_str().unwrap_or(name).trim();
        if [name, id, source]
            .iter()
            .any(|s| s.is_empty() || s.len() > 2048 || s.chars().any(char::is_control))
        {
            return None;
        }
        let tags = row["tags"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect();
        Some(Self {
            name: name.into(),
            identifier: id.into(),
            source: source.into(),
            description: row["description"].as_str().unwrap_or_default().into(),
            tags,
        })
    }
    pub fn matches_query(&self, q: &str) -> bool {
        format!(
            "{} {} {} {}",
            self.name,
            self.identifier,
            self.description,
            self.tags.join(" ")
        )
        .to_lowercase()
        .contains(&q.to_lowercase())
    }
}
pub type Files = BTreeMap<String, Vec<u8>>;
pub fn is_bytecode_path(path: &str) -> bool {
    let path = path.trim().replace('\\', "/").to_ascii_lowercase();
    let mut parts = path
        .split('/')
        .filter(|s| !matches!(*s, "" | "."))
        .map(|s| s.trim_end_matches([' ', '.']));
    parts.clone().any(|p| p == "__pycache__")
        || parts
            .next_back()
            .is_some_and(|p| p.ends_with(".pyc") || p.ends_with(".pyo"))
}

pub fn matches_allowed_support_dirs(value: &str) -> bool {
    matches!(
        value,
        "references" | "templates" | "scripts" | "assets" | "examples"
    )
}

crate::native::inputs::fields! {
    @module option_inputs;
    Fm {
        metadata => {},
    }
}
