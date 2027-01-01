use super::i18n_layers::{Catalog, Source};
use serde_json::{json, Value};
use std::collections::BTreeSet;
pub fn bundled_info(lang: &str) -> Option<(&'static str, bool)> {
    Some(match lang {
        "af" => ("Afrikaans", false),
        "ar" => ("العربية", true),
        "de" => ("Deutsch", false),
        "en" => ("English", false),
        "es" => ("Español", false),
        "fr" => ("Français", false),
        "ga" => ("Gaeilge", false),
        "hu" => ("Magyar", false),
        "it" => ("Italiano", false),
        "ja" => ("日本語", false),
        "ko" => ("한국어", false),
        "pt" => ("Português", false),
        "ru" => ("Русский", false),
        "tr" => ("Türkçe", false),
        "uk" => ("Українська", false),
        "zh" => ("简体中文", false),
        "zh-hant" => ("繁體中文", false),
        _ => return None,
    })
}
impl Catalog {
    pub fn language_options(&self) -> Vec<Value> {
        let mut ids: Vec<_> = self.languages().into_iter().collect();
        ids.sort_by_key(|id| *id != "en");
        ids.into_iter()
            .map(|id| {
                let mut source = "bundled";
                let mut surfaces = BTreeSet::new();
                let mut info = None;
                for e in self.entries.iter().filter(|e| e.lang == id) {
                    surfaces.insert(e.surface.as_str());
                    match &e.source {
                        Source::Overlay if bundled_info(id).is_none() && source == "bundled" => {
                            source = "overlay"
                        }
                        Source::Pack {
                            source: s,
                            endonym,
                            rtl,
                        } => {
                            source = if s.is_empty() { "plugin" } else { s };
                            if let Some(name) = endonym.as_deref().filter(|s| !s.is_empty()) {
                                info = Some((name, *rtl))
                            } else if info.is_none_or(|(name, _)| name == id) {
                                info = Some((id, *rtl))
                            }
                        }
                        _ => {}
                    }
                }
                let (name, rtl) = bundled_info(id).or(info).unwrap_or((id, false));
                json!({"id":id,"endonym":name,"rtl":rtl,"source":source,"surfaces":surfaces})
            })
            .collect()
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Pack {
        source || "plugin",
    }
}
