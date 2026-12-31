use super::i18n_layers::{normalize_language_id, Catalog, Messages};
use std::collections::BTreeMap;
fn alias(id: &str) -> Option<&'static str> {
    Some(match id {
        "english" => "en",
        "en-us" => "en",
        "en-gb" => "en",
        "chinese" => "zh",
        "mandarin" => "zh",
        "zh-cn" => "zh",
        "zh-hans" => "zh",
        "zh-sg" => "zh",
        "traditional-chinese" => "zh-hant",
        "zh-tw" => "zh-hant",
        "zh-hk" => "zh-hant",
        "zh-mo" => "zh-hant",
        "japanese" => "ja",
        "jp" => "ja",
        "ja-jp" => "ja",
        "german" => "de",
        "deutsch" => "de",
        "de-de" => "de",
        "de-at" => "de",
        "de-ch" => "de",
        "spanish" => "es",
        "español" => "es",
        "espanol" => "es",
        "es-es" => "es",
        "es-mx" => "es",
        "es-ar" => "es",
        "french" => "fr",
        "français" => "fr",
        "france" => "fr",
        "fr-fr" => "fr",
        "fr-be" => "fr",
        "fr-ca" => "fr",
        "fr-ch" => "fr",
        "ukrainian" => "uk",
        "ukrainisch" => "uk",
        "українська" => "uk",
        "uk-ua" => "uk",
        "ua" => "uk",
        "turkish" => "tr",
        "türkçe" => "tr",
        "tr-tr" => "tr",
        "afrikaans" => "af",
        "af-za" => "af",
        "korean" => "ko",
        "한국어" => "ko",
        "ko-kr" => "ko",
        "italian" => "it",
        "italiano" => "it",
        "it-it" => "it",
        "it-ch" => "it",
        "irish" => "ga",
        "gaeilge" => "ga",
        "ga-ie" => "ga",
        "portuguese" => "pt",
        "português" => "pt",
        "portugues" => "pt",
        "pt-pt" => "pt",
        "pt-br" => "pt",
        "brazilian" => "pt",
        "brasileiro" => "pt",
        "russian" => "ru",
        "русский" => "ru",
        "ru-ru" => "ru",
        "hungarian" => "hu",
        "magyar" => "hu",
        "hu-hu" => "hu",
        "arabic" => "ar",
        "العربية" => "ar",
        "ar-sa" => "ar",
        "ar-eg" => "ar",
        "ar-ae" => "ar",
        "ar-ma" => "ar",
        "ar-dz" => "ar",
        _ => return None,
    })
}
impl Catalog {
    pub fn resolve_language_id(&self, value: &str) -> Option<String> {
        let key = normalize_language_id(value);
        let supported = self.languages();
        for id in [Some(key.as_str()), alias(&key), key.split('-').next()]
            .into_iter()
            .flatten()
        {
            if supported.contains(id) {
                return Some(id.to_owned());
            }
        }
        None
    }
    pub fn get_language(&self, env: Option<&str>, config: &str) -> String {
        self.resolve_language_id(env.filter(|s| !s.is_empty()).unwrap_or(config))
            .unwrap_or_else(|| "en".into())
    }
    pub fn surface_catalog(&self, lang: &str, surface: &str) -> Messages {
        self.merged(&self.get_language(None, lang), surface, surface != "core")
    }
    pub fn t(&self, lang: &str, key: &str, args: &BTreeMap<String, String>) -> String {
        let lang = self.get_language(None, lang);
        let value = self
            .merged(&lang, "core", true)
            .remove(key)
            .or_else(|| self.merged("en", "core", true).remove(key))
            .unwrap_or_else(|| key.to_owned());
        if args.is_empty() {
            return value;
        }
        format_fields(&value, args).unwrap_or(value)
    }
}
fn format_fields(text: &str, args: &BTreeMap<String, String>) -> Option<String> {
    let mut chars = text.chars().peekable();
    let mut result = String::new();
    while let Some(c) = chars.next() {
        match c {
            '{' | '}' if chars.peek() == Some(&c) => {
                chars.next();
                result.push(c)
            }
            '{' => {
                let mut key = String::new();
                loop {
                    let ch = chars.next()?;
                    if ch == '}' {
                        break;
                    }
                    if !ch.is_alphanumeric() && ch != '_' {
                        return None;
                    }
                    key.push(ch)
                }
                result.push_str(args.get(&key)?)
            }
            '}' => return None,
            _ => result.push(c),
        }
    }
    Some(result)
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[
        Input::new("AMATERAS_BUNDLED_LOCALES", InputType::Text, None),
        Input::new("AMATERAS_LANGUAGE", InputType::Text, None),
    ]
};
