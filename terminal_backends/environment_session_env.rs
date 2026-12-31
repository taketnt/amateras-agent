//! Non-secret terminal settings and control line decoding. No parent environment is copied.
use std::collections::BTreeMap;

#[derive(Clone, Default, PartialEq, Eq)]
pub struct SessionEnv(BTreeMap<String, String>);
impl SessionEnv {
    pub fn new(values: &BTreeMap<String, String>) -> Result<Self, &'static str> {
        for (k, v) in values {
            let ok = match k.as_str() {
                "LANG" | "LC_ALL" | "LC_CTYPE" | "TERM" | "TZ" => {
                    !v.is_empty()
                        && v.len() <= 96
                        && v.bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"_+.-/".contains(&b))
                        && !v.starts_with('/')
                        && !v.contains("..")
                }
                "COLUMNS" | "LINES" => v.parse::<u16>().is_ok_and(|n| n != 0),
                "NO_COLOR" => matches!(v.as_str(), "" | "0" | "1"),
                _ => false,
            };
            if !ok {
                return Err("unsupported session environment setting");
            }
        }
        Ok(Self(values.clone()))
    }
    pub fn values(&self) -> &BTreeMap<String, String> {
        &self.0
    }
}
pub fn cwd_marker(id: &str) -> String {
    format!("__AMATERAS_CWD_{id}__")
}
pub fn cwd_fallback_marker(id: &str) -> String {
    format!("__AMATERAS_CWDFB_{id}__")
}
pub fn pipe_marker(id: &str) -> String {
    format!("__AMATERAS_PIPE_{id}__")
}
pub fn can_capture_pipestatus(command: &str) -> bool {
    !command.contains("<<") && !command.ends_with('\\')
}
pub fn valid_cwd(s: &str) -> bool {
    s.starts_with('/') && !s.chars().any(char::is_control) && s.len() <= 4096
}
pub fn cwd_fallback_path<'a>(line: &'a str, marker: &str) -> Option<&'a str> {
    if marker.is_empty() {
        return None;
    }
    line.strip_prefix(marker)?
        .strip_suffix(marker)
        .filter(|v| valid_cwd(v))
}
pub fn split_cwd_fallback(output: &str, marker: &str) -> Option<(String, String)> {
    let mut offset = 0usize;
    for line in output.split_inclusive('\n') {
        let value = line.strip_suffix('\n')?;
        if let Some(path) = cwd_fallback_path(value, marker) {
            let before = offset.saturating_sub(1usize);
            return Some((
                path.into(),
                format!("{}{}", &output[..before], &output[offset + line.len()..]),
            ));
        }
        offset += line.len();
    }
    None
}
pub fn split_cwd_marker(output: &str, marker: &str) -> Option<(Option<String>, String)> {
    if marker.is_empty() {
        return None;
    }
    let last = output.rfind(marker)?;
    let first = output[..last].rfind(marker)?;
    if last - first > 4096 {
        return None;
    }
    let value = &output[first + marker.len()..last];
    let start = output[..first].rfind('\n').unwrap_or(first);
    let end = output[last + marker.len()..]
        .find('\n')
        .map_or(output.len(), |n| last + marker.len() + n + 1);
    Some((
        (!value.is_empty()).then(|| value.to_owned()),
        format!("{}{}", &output[..start], &output[end..]),
    ))
}
pub fn pipeline_status(value: &str) -> Option<Vec<i32>> {
    value.split_whitespace().map(|s| s.parse().ok()).collect()
}

crate::native::patterns::compiled!(
    SHELL_ENV_NAME_PATTERN,
    r#"\A(?:^[A-Za-z_][A-Za-z0-9_]*$)\z"#
);
