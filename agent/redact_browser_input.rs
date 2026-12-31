use regex_lite::Regex;
use std::sync::LazyLock;
/// Diagnostic snippets cannot safely evaluate expressions. If a browser input
/// operation is present, elide the snippet including preceding bindings.
pub fn mask_typed_browser_text(text: &str) -> String {
    static OP: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?i)\b(?:insert_text|insertText|fill|type_text|typeText|send_keys|sendKeys)\s*\(",
        )
        .expect("browser input")
    });
    if OP.is_match(text) {
        "[redacted browser input]".into()
    } else {
        text.into()
    }
}
