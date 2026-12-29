pub const BACKEND_ENV: &str = "AMATERAS_CONFIG_BACKEND";

/// Resolve after the deployment's environment loader has run, without opening a backend.
pub fn selected_backend_name(
    bootstrap: impl FnOnce(),
    env: impl FnOnce(&str) -> Option<String>,
) -> String {
    bootstrap();
    let name = env(BACKEND_ENV).unwrap_or_default().trim().to_lowercase();
    if name.is_empty() {
        "file".into()
    } else {
        name
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn bootstrap_precedes_lookup() {
        let loaded = Cell::new(false);
        let name = selected_backend_name(
            || loaded.set(true),
            |key| {
                assert!(loaded.get());
                assert_eq!(key, "AMATERAS_CONFIG_BACKEND");
                Some(" FILE ".into())
            },
        );
        assert_eq!(name, "file");
        assert_eq!(selected_backend_name(|| {}, |_| None), "file");
    }
}
