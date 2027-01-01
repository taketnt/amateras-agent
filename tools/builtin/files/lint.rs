use serde_json::{json, Value};
pub trait LocalLint {
    fn check(&self, extension: &str, text: &str) -> Result<(), String>;
}
pub struct JsonOnly;
impl LocalLint for JsonOnly {
    fn check(&self, extension: &str, text: &str) -> Result<(), String> {
        if extension != "json" {
            return Err("local parser unavailable".into());
        }
        serde_json::from_str::<Value>(super::models::strip_bom(text))
            .map(|_| ())
            .map_err(|e| {
                format!(
                    "JSON syntax error at line {}, column {}",
                    e.line(),
                    e.column()
                )
            })
    }
}
pub fn check(path: &str, text: &str, checker: &dyn LocalLint) -> Result<Value, String> {
    let ext = path
        .rsplit_once('.')
        .map(|v| v.1.to_ascii_lowercase())
        .unwrap_or_default();
    if !matches!(ext.as_str(), "json" | "yaml" | "yml" | "toml" | "py") {
        return Ok(json!({"status":"skipped","message":"no local parser"}));
    }
    match checker.check(&ext, text) {
        Ok(()) => Ok(json!({"status":"ok","output":""})),
        Err(msg) if ext == "py" => Ok(json!({"status":"skipped","message":msg})),
        Err(msg) => Err(msg),
    }
}
pub fn delta(before: &str, after: &str) -> String {
    let old: std::collections::BTreeSet<_> = before.lines().collect();
    after
        .lines()
        .filter(|l| !old.contains(l))
        .collect::<Vec<_>>()
        .join("\n")
}
pub fn local_linter(extension: &str, trusted: bool, lsp: bool) -> Option<&'static [&'static str]> {
    match extension {
        ".js" => Some(&["node", "--check"]),
        ".ts" if trusted && !lsp => Some(&["npx", "--no-install", "tsc", "--noEmit"]),
        ".go" if trusted && !lsp => Some(&["go", "vet"]),
        ".rs" if trusted && !lsp => Some(&["rustfmt", "--check"]),
        _ => None,
    }
}

crate::hermes_cli::config::readers! {
    LspCfg {
        trusted_workspaces,
    }
}

pub fn lookup_linters(key: &str) -> Option<&'static str> {
    match key {
        ".js" => Some("node --check {file} 2>&1"),
        ".ts" => Some("npx --no-install tsc --noEmit {file} 2>&1"),
        ".go" => Some("go vet {file} 2>&1"),
        ".rs" => Some("rustfmt --check {file} 2>&1"),
        _ => None,
    }
}

crate::native::patterns::compiled!(
    NPM_OFFLINE_PATTERN,
    r#"(?m)^npm (?:error|err!) code (?:enotcached|enotfound|eai_again)\s*$"#
);

crate::native::inputs::fields! {
    @module option_inputs;
    LspCfg {
        trusted_workspaces,
    }
}
