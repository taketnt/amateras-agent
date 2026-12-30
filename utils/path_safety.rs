use super::path_containment::is_within;
use std::path::{Component, Path};

pub fn validate_within_dir(path: &Path, root: &Path) -> Option<String> {
    (!is_within(path, root, true)).then(|| {
        format!(
            "Path escapes allowed directory: {} outside {}",
            path.display(),
            root.display()
        )
    })
}
pub fn has_traversal_component(path: &str) -> bool {
    Path::new(path)
        .components()
        .any(|part| part == Component::ParentDir)
}
pub fn has_unsafe_path_chars(path: &str) -> bool {
    path.chars().any(|c| {
        matches!(
            c,
            '\0'..='\x1f' | '\x7f' | '\u{85}' | '\u{2028}' | '\u{2029}'
        )
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn traversal_and_control_boundaries() {
        assert!(has_traversal_component("a/../b"));
        assert!(!has_traversal_component("a/..b"));
        for c in ['\0', '\n', '\x7f', '\u{85}', '\u{2029}'] {
            assert!(has_unsafe_path_chars(&format!("日{c}本")))
        }
        assert!(!has_unsafe_path_chars("日 本..."));
    }
}

#[cfg(test)]
mod tool_path_tests {
    use super::*;
    #[test]
    fn validate_boundaries() {
        let root = std::env::current_dir().unwrap();
        assert!(validate_within_dir(&root, &root).is_none());
        assert!(validate_within_dir(&root.join("missing/../leaf"), &root).is_none());
        assert!(validate_within_dir(&root.join(".."), &root).is_some());
        for c in ['\u{1f}', '\u{85}', '\u{2028}', '\u{2029}'] {
            assert!(has_unsafe_path_chars(&c.to_string()));
        }
        assert!(!has_unsafe_path_chars("\u{80}"));
    }
}
