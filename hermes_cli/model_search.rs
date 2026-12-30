//! Picker-only aliases. Provider requests retain their original model identifiers.
fn aliases(model: &str) -> Option<(&'static str, &'static str)> {
    match model {
        "k3" => Some(("kimi-k3", "kimi")),
        "x-preview-f-free" => Some(("ox-alpha", "ox")),
        _ => None,
    }
}

pub fn model_alias_canonical(model: &str) -> String {
    let key = model
        .trim_matches(super::input_sanitize::whitespace)
        .to_lowercase();
    match aliases(&key) {
        Some((slug, _)) => slug.into(),
        None => key,
    }
}

pub fn model_search_text(model: &str) -> String {
    let id = model.trim_matches(super::input_sanitize::whitespace);
    if id.is_empty() {
        return model.into();
    }
    match aliases(&id.to_lowercase()) {
        Some((slug, token)) => format!("{id} {slug} {token}"),
        None => id.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn separator_wrapped_alias_preserves_case() {
        assert_eq!(model_search_text("\u{1f}K3\u{1c}"), "K3 kimi-k3 kimi");
        assert_eq!(model_alias_canonical("\u{1d}K3"), "kimi-k3");
        assert_eq!(model_search_text("\u{1e}"), "\u{1e}");
    }

    #[test]
    fn deduplicate_bare_ids_but_preserve_search_case() {
        assert_eq!(
            model_alias_canonical(" K3 "),
            model_alias_canonical("kimi-k3")
        );
        assert_eq!(model_alias_canonical("X-preview-f-free"), "ox-alpha");
        assert_eq!(model_search_text(" K3 "), "K3 kimi-k3 kimi");
        assert_eq!(
            model_search_text("X-preview-f-free"),
            "X-preview-f-free ox-alpha ox"
        );
        assert_eq!(model_search_text(" vendor/K3 "), "vendor/K3");
        assert_eq!(model_search_text(" \t"), " \t");
        assert_eq!(model_alias_canonical(" \t"), "");
    }
}
