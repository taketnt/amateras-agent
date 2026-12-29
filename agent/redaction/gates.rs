pub const SECRET_HEADER_LITERALS: &[&str] = &[
    "api-key",
    "apikey",
    "api-token",
    "auth-token",
    "access-token",
];
pub const COOKIE_LITERALS: &[&str] = &["cookie"];
pub const CURL_HEADER_LITERALS: &[&str] = &["-h"];
pub const FIELD_KEY_LITERALS: &[&str] = &[
    "key",
    "token",
    "secret",
    "pass",
    "pwd",
    "bearer",
    "credential",
    "authorization",
];
pub const CLI_FLAG_LITERALS: &[&str] = &[
    "-pass",
    "-token",
    "-api",
    "-client",
    "-access",
    "-account",
    "-auth",
    "-session",
    "-secret",
    "-bearer",
    "-credential",
];
pub const CONTAINER_CLI_LITERALS: &[&str] = &["docker", "podman", "nerdctl"];
pub const CONNSTR_LITERALS: &[&str] = &["accountkey", "sharedaccesskey", "sharedaccesssignature"];
pub const KV_PASSWORD_LITERALS: &[&str] = &["password", "pwd"];
pub const BASIC_PAIR_NAME_LITERALS: &[&str] = &[
    "auth", "basic", "cred", "login", "proxy", "userpass", "userinfo",
];
pub const DB_SCHEME_LITERALS: &[&str] =
    &["postgres", "mysql", "mariadb", "mongodb", "redis", "amqp"];
pub const WEBHOOK_LITERALS: &[&str] = &[
    "hooks.slack",
    "webhooks/",
    "office.com",
    "logic.azure.com",
    "api.powerplatform.com",
];

pub fn fold(text: &str) -> String {
    text.to_lowercase()
        .replace("i\u{0307}", "i")
        .replace('ı', "i")
        .replace('ſ', "s")
}
#[derive(Default)]
pub struct FoldedText {
    text: String,
    low: String,
}
impl FoldedText {
    pub fn contains(&mut self, text: &str, literals: &[&str]) -> bool {
        if self.text != text {
            self.text = text.into();
            self.low = fold(text)
        }
        literals.iter().any(|s| self.low.contains(*s))
    }
}
pub struct LiteralGates {
    entries: Vec<String>,
    word_start: bool,
}
pub fn compile_literal_gates(literals: &[&str], word_start: bool) -> LiteralGates {
    LiteralGates {
        entries: literals
            .iter()
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string())
            .collect(),
        word_start,
    }
}
impl LiteralGates {
    pub fn is_match(&self, text: &str) -> bool {
        text.char_indices().any(|(i, _)| {
            (!self.word_start || i == 0 || !text.as_bytes()[i - 1].is_ascii_alphanumeric())
                && self.entries.iter().any(|s| text[i..].starts_with(s))
        })
    }
}
/// Conservative pre-gates. A positive result requires a full policy pass.
pub fn needs_shape_scan(text: &str) -> bool {
    text.contains(['.', ':', '+']) || text.contains("//")
}
#[test]
fn unicode_gates() {
    assert_eq!(fold("KeY İıſ"), "key iis");
    let g = compile_literal_gates(&["x-"], true);
    assert!(g.is_match("_x-"));
    assert!(!g.is_match("ax-"));
}
