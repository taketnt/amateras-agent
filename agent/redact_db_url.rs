use regex_lite::Regex;
use std::sync::LazyLock;
pub fn mask(text: &str) -> String {
    static USERINFO: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"([a-zA-Z][a-zA-Z0-9+.-]*://)[^/?#\s"']+@"#).expect("url credentials")
    });
    static PASSWORD: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?i)([?&;](?:sslpassword|password|passwd|pwd|access_token|api_key|token|signature|x-amz-signature)=)[^&#\s"'<>]+"#).expect("query credentials")
    });
    let safe = USERINFO.replace_all(text, "$1***@");
    PASSWORD.replace_all(&safe, "$1***").into_owned()
}

pub fn matches_userinfo_placeholder_words(value: &str) -> bool {
    matches!(
        value,
        "password" | "passwd" | "pass" | "pw" | "pwd" | "secret" | "token"
    )
}
