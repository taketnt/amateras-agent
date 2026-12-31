use serde_json::Value;
pub fn chat_keeps_phone_numbers(config: &Value) -> bool {
    config["security"]["redact_phone_numbers"] == false
}
pub fn mask(text: &str) -> String {
    use std::sync::LazyLock;
    static PHONE: LazyLock<regex_lite::Regex> = LazyLock::new(|| {
        regex_lite::Regex::new(r"\+[1-9][0-9 ()-]{6,24}[0-9]").expect("phone pattern")
    });
    PHONE
        .replace_all(text, |c: &regex_lite::Captures<'_>| {
            let s = &c[0];
            if (8..=15).contains(&s.bytes().filter(u8::is_ascii_digit).count()) {
                "***".to_string()
            } else {
                s.to_string()
            }
        })
        .into_owned()
}
