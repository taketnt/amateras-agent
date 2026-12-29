//! Target path conversion is independent of the operating system of the agent.
use serde_json::Value;

pub fn shell_path(text: &str, windows: bool) -> String {
    if !windows {
        return text.into();
    }
    let b = text.as_bytes();
    if b.len() >= 2
        && b[0].is_ascii_alphabetic()
        && b[1] == b':'
        && (b.len() == 2 || matches!(b[2], b'/' | b'\\'))
    {
        return format!(
            "/{}/{}",
            (b[0] as char).to_ascii_lowercase(),
            text[2..].trim_start_matches(['/', '\\']).replace('\\', "/")
        );
    }
    text.replace('\\', "/")
}
pub fn native_path(text: &str, windows: bool) -> String {
    let b = text.as_bytes();
    if windows
        && b.len() >= 2
        && b[0] == b'/'
        && b[1].is_ascii_alphabetic()
        && (b.len() == 2 || b[2] == b'/')
    {
        return format!(
            "{}:/{}",
            (b[1] as char).to_ascii_uppercase(),
            text.get(3..).unwrap_or("")
        );
    }
    text.into()
}
pub fn device_path(filepath: &str, descriptor: &Value, cwd: Option<&str>) -> String {
    let windows = descriptor["os"] == "windows";
    let home = shell_path(descriptor["home"].as_str().unwrap_or_default(), windows);
    let home = home.trim_end_matches('/');
    let mut text = shell_path(filepath.trim(), windows);
    if !home.is_empty() && (text == "~" || text.starts_with("~/")) {
        text = format!("{home}{}", &text[1..]);
    }
    if !text.starts_with(['/', '~']) {
        let base = cwd
            .filter(|s| !s.is_empty())
            .or_else(|| descriptor["cwd"].as_str().filter(|s| !s.is_empty()))
            .unwrap_or(if home.is_empty() { "/" } else { home });
        let mut joined = shell_path(base, windows);
        if !joined.ends_with('/') {
            joined.push('/');
        }
        joined.push_str(&text);
        text = joined;
    }
    let prefix = if text.starts_with("//") && !text.starts_with("///") {
        "//"
    } else if text.starts_with('/') {
        "/"
    } else {
        ""
    };
    let mut parts = Vec::new();
    for part in text.split('/') {
        match part {
            "" | "." => {}
            ".." if !prefix.is_empty() => {
                parts.pop();
            }
            _ => parts.push(part),
        }
    }
    if prefix.is_empty() && parts.is_empty() {
        return ".".into();
    }
    format!("{prefix}{}", parts.join("/"))
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn target_paths() {
        let d = json!({"os":"windows","home":"C:\\Users\\me","cwd":"D:\\src\\a"});
        assert_eq!(device_path("..\\b", &d, None), "/d/src/b");
        assert_eq!(
            native_path(&device_path("~/out", &d, None), true),
            "C:/Users/me/out"
        );
        assert_eq!(shell_path("C:local", true), "C:local");
        assert_eq!(
            device_path("//host/share/a/../b", &Value::Null, None),
            "//host/share/b"
        );
    }
}
