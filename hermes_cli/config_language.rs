pub const DISPLAY_LANGUAGE_KEY: &str = "display.language";

pub trait Languages {
    fn discover_plugins(&mut self) -> Result<(), String>;
    fn reset_cache(&mut self);
    fn resolve(&self, value: &str) -> Option<String>;
    fn supported(&self) -> Vec<String>;
}

pub fn resolve_display_language(value: &str, catalog: &mut impl Languages) -> Option<String> {
    let _ = catalog.discover_plugins();
    catalog.reset_cache();
    catalog.resolve(value)
}

pub fn display_language_error(value: &str, catalog: &mut impl Languages) -> Option<String> {
    if value.trim().is_empty() || resolve_display_language(value, catalog).is_some() {
        return None;
    }
    let available = catalog.supported().join(", ");
    Some(format!(
        "✗ Unknown language '{value}' for {DISPLAY_LANGUAGE_KEY}. Available: {available}.\n  Install a language pack plugin (amateras plugins install <pack>) or drop <AMATERAS_HOME>/locales/<id>.yaml to add one."
    ))
}

impl Languages for crate::agent::i18n_layers::Catalog {
    fn discover_plugins(&mut self) -> Result<(), String> {
        Ok(())
    }
    fn reset_cache(&mut self) {}
    fn resolve(&self, value: &str) -> Option<String> {
        self.resolve_language_id(value)
    }
    fn supported(&self) -> Vec<String> {
        self.languages().into_iter().map(str::to_owned).collect()
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Catalog(bool);

    impl Languages for Catalog {
        fn discover_plugins(&mut self) -> Result<(), String> {
            Err("broken plugin".into())
        }

        fn reset_cache(&mut self) {
            self.0 = true;
        }

        fn resolve(&self, value: &str) -> Option<String> {
            (self.0 && value == "ja-JP").then(|| "ja".into())
        }

        fn supported(&self) -> Vec<String> {
            vec!["ja".into()]
        }
    }

    #[test]
    fn bundled_language_survives_discovery_failure() {
        let mut catalog = Catalog::default();
        assert!(display_language_error(" ", &mut catalog).is_none());
        assert!(!catalog.0);
        assert!(display_language_error("ja-JP", &mut catalog).is_none());
        assert!(display_language_error("xx", &mut catalog)
            .unwrap()
            .contains("Available: ja."));
    }
}
