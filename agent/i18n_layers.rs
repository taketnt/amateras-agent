//! Locale sources are supplied explicitly. One catalog per profile.
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
pub type Messages = BTreeMap<String, String>;
pub const SURFACES: [&str; 3] = ["core", "tui", "desktop"];
pub fn normalize_language_id(raw: &str) -> String {
    raw.trim().to_lowercase().replace('_', "-")
}
pub fn is_language_id(raw: &str) -> bool {
    valid_id(&normalize_language_id(raw))
}
pub fn valid_id(id: &str) -> bool {
    let mut parts = id.split('-');
    let head = parts.next().unwrap_or_default();
    (2..=3).contains(&head.len())
        && head.bytes().all(|c| c.is_ascii_lowercase())
        && parts.all(|s| {
            (2..=8).contains(&s.len())
                && s.bytes()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        })
}
pub fn flatten(value: &Value) -> Result<Messages, String> {
    fn visit(v: &Value, prefix: &str, out: &mut Messages, depth: usize) -> Result<(), String> {
        if depth > 64 {
            return Err("locale nesting limit".into());
        }
        match v {
            Value::Object(map) => {
                for (k, child) in map {
                    if k.trim().is_empty() {
                        return Err("empty locale key".into());
                    }
                    let name = if prefix.is_empty() {
                        k.clone()
                    } else {
                        format!("{prefix}.{k}")
                    };
                    visit(child, &name, out, depth + 1)?;
                }
            }
            Value::String(text) if !prefix.is_empty() => {
                if out.insert(prefix.to_string(), text.clone()).is_some() {
                    return Err(format!("duplicate locale key: {prefix}"));
                }
            }
            _ => return Err(format!("expected text at {prefix}")),
        }
        Ok(())
    }
    let mut out = Messages::new();
    visit(value, "", &mut out, 0)?;
    Ok(out)
}
#[derive(Clone)]
pub enum Source {
    Bundled,
    Overlay,
    Pack {
        source: String,
        endonym: Option<String>,
        rtl: bool,
    },
}
pub(super) struct Layer {
    pub id: u64,
    pub lang: String,
    pub surface: String,
    pub source: Source,
    pub messages: Messages,
}
#[derive(Default)]
pub struct Catalog {
    pub(super) entries: Vec<Layer>,
    next: u64,
}
impl Catalog {
    pub fn load_yaml(
        &mut self,
        lang: &str,
        surface: &str,
        source: Source,
        yaml: &str,
    ) -> Result<u64, String> {
        let value = crate::hermes_cli::config_backend::parse(yaml)?;
        self.register(lang, surface, source, &value)
    }
    pub fn register(
        &mut self,
        lang: &str,
        surface: &str,
        source: Source,
        value: &Value,
    ) -> Result<u64, String> {
        let lang = normalize_language_id(lang);
        if !valid_id(&lang) || !SURFACES.contains(&surface) {
            return Err("invalid locale or surface".into());
        }
        let messages = flatten(value)?;
        self.next = self
            .next
            .checked_add(1)
            .ok_or("locale generation exhausted")?;
        if !matches!(source, Source::Pack { .. }) {
            self.entries.retain(|e| {
                e.lang != lang
                    || e.surface != surface
                    || std::mem::discriminant(&e.source) != std::mem::discriminant(&source)
            })
        }
        self.entries.push(Layer {
            id: self.next,
            lang,
            surface: surface.into(),
            source,
            messages,
        });
        Ok(self.next)
    }
    pub fn unregister_pack(&mut self, id: u64) -> bool {
        let old = self.entries.len();
        self.entries
            .retain(|e| e.id != id || !matches!(e.source, Source::Pack { .. }));
        old != self.entries.len()
    }
    pub fn languages(&self) -> BTreeSet<&str> {
        self.entries
            .iter()
            .map(|e| e.lang.as_str())
            .chain(["en"])
            .collect()
    }
    pub(super) fn merged(&self, lang: &str, surface: &str, bundled: bool) -> Messages {
        let mut result = Messages::new();
        for priority in 0..3 {
            for entry in self
                .entries
                .iter()
                .filter(|e| e.lang == lang && e.surface == surface)
            {
                let layer = match entry.source {
                    Source::Bundled if !bundled => continue,
                    Source::Bundled => 0,
                    Source::Overlay => 1,
                    Source::Pack { .. } => 2,
                };
                if layer == priority {
                    result.extend(entry.messages.clone())
                }
            }
        }
        result
    }
}

crate::native::records::record! {
    pub struct PackEntry {
        lang: String,
        surface: String,
        messages: std::collections::BTreeMap<String, String>,
        source: String,
        endonym: Option<String> => null,
        rtl: bool => false,
        token: i64 => 0,
    }
}

crate::native::patterns::compiled!(LANGUAGE_ID_PATTERN, r#"^[a-z]{2,3}(-[a-z0-9]{2,8})*$"#);

crate::native::patterns::compiled!(
    LOCALE_FILE_PATTERN,
    r#"^(?P<lang>[a-z]{2,3}(?:-[a-z0-9]{2,8})*)(?:\.(?P<surface>[a-z]+))?\.ya?ml$"#
);
