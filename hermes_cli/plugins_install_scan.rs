//! Bounded inspection of an immutable local inventory. No plugin is imported or executed.
use super::{
    plugin_validate_desktop as desktop,
    plugins_install_scan_context::{classify, Context},
};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

pub const MAX_PLUGIN_FILE_COUNT: usize = 400;
pub const MAX_PLUGIN_TOTAL_SIZE_KB: usize = 10 * 1024;
pub const MAX_PLUGIN_SINGLE_FILE_KB: usize = 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    Low,
    Medium,
    High,
    Critical,
}

#[derive(Clone, Debug)]
pub struct Finding {
    pub file: String,
    pub line: usize,
    pub severity: Severity,
    pub category: String,
}

pub struct File<'a> {
    pub path: &'a str,
    /// None for a link, unreadable entry or non-regular object.
    pub bytes: Option<&'a [u8]>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Safe,
    Caution,
    Dangerous,
}

pub struct ScanResult {
    verdict: Verdict,
    findings: Vec<Finding>,
    fingerprint: [u8; 32],
}

impl ScanResult {
    pub fn verdict(&self) -> Verdict {
        self.verdict
    }
    pub fn findings(&self) -> &[Finding] {
        &self.findings
    }
    pub fn fingerprint(&self) -> [u8; 32] {
        self.fingerprint
    }
}

pub trait LocalReview {
    /// Return only opaque categories and source locations. Unavailable analysis must return Err.
    fn inspect(
        &self,
        path: &str,
        bytes: &[u8],
        context: Context,
    ) -> Result<Vec<(Severity, usize, String)>, &'static str>;
}

fn valid_path(path: &str) -> bool {
    !path.contains(['\\', ':'])
        && !path.chars().any(char::is_control)
        && path
            .split('/')
            .all(|s| !s.is_empty() && !s.ends_with(['.', ' ']) && !matches!(s, "." | ".."))
}

pub fn scan_plugin(files: &[File<'_>], complete: bool, host: &impl LocalReview) -> ScanResult {
    let mut findings = Vec::new();
    let mut hash = Sha256::new();
    let mut paths = BTreeSet::new();
    let mut total = 0usize;
    let mut add = |path: &str, severity, line, category: &str| {
        findings.push(Finding {
            file: path.into(),
            severity,
            line,
            category: category.into(),
        })
    };
    if !complete || files.is_empty() || files.len() > MAX_PLUGIN_FILE_COUNT {
        add(
            "(directory)",
            Severity::Critical,
            0,
            "incomplete or excessive inventory",
        );
    } else {
        let root_entry = files.iter().any(|f| f.path == "plugin.js");
        let mut sorted: Vec<_> = files.iter().collect();
        sorted.sort_by_key(|f| f.path);
        for f in sorted {
            let path = f.path;
            if !valid_path(path) || !paths.insert(path.to_lowercase()) {
                add(
                    "(invalid path)",
                    Severity::Critical,
                    0,
                    "invalid or duplicate path",
                );
                continue;
            }
            let Some(data) = f.bytes else {
                add(path, Severity::Critical, 0, "not a readable regular file");
                continue;
            };
            total = total.saturating_add(data.len());
            if total > MAX_PLUGIN_TOTAL_SIZE_KB * 1024
                || data.len() > MAX_PLUGIN_SINGLE_FILE_KB * 1024
            {
                add(path, Severity::Critical, 0, "scan budget exceeded");
                continue;
            }
            hash.update((path.len() as u64).to_be_bytes());
            hash.update(path.as_bytes());
            hash.update((data.len() as u64).to_be_bytes());
            hash.update(data);
            if matches!(
                path.to_ascii_lowercase().rsplit_once('.').map(|p| p.1),
                Some("pyc" | "pyo")
            ) {
                add(path, Severity::Critical, 0, "unverifiable bytecode");
                continue;
            }
            if desktop::is_desktop_surface(path, root_entry) {
                let Ok(source) = std::str::from_utf8(data) else {
                    add(path, Severity::Critical, 0, "unreadable desktop source");
                    continue;
                };
                for (rule, line) in desktop::desktop_surface_findings(source) {
                    add(path, Severity::Critical, line, rule);
                }
                for (rule, line) in desktop::desktop_review_findings(source) {
                    add(path, Severity::Medium, line, rule);
                }
            }
            match host.inspect(path, data, classify(path)) {
                Ok(hits) => {
                    for (severity, line, category) in hits {
                        add(path, severity, line, &category);
                    }
                }
                Err(_) => add(path, Severity::Critical, 0, "analysis unavailable"),
            }
        }
    }
    let verdict = if findings.iter().any(|f| f.severity >= Severity::High) {
        Verdict::Dangerous
    } else if findings.is_empty() {
        Verdict::Safe
    } else {
        Verdict::Caution
    };
    ScanResult {
        verdict,
        findings,
        fingerprint: hash.finalize().into(),
    }
}

/// A scan is only one admission condition. The publisher must verify the same bytes
/// and separately obtain authorization before installing anything.
pub fn should_allow_plugin_install(result: &ScanResult, force: bool) -> Option<bool> {
    match result.verdict {
        Verdict::Safe => Some(true),
        Verdict::Caution => force.then_some(true),
        Verdict::Dangerous => Some(false),
    }
}

pub fn matches_code_exempt_pattern_ids(value: &str) -> bool {
    matches!(
        value,
        "python_environ_get_secret"
            | "python_getenv_secret"
            | "python_os_environ"
            | "node_process_env"
            | "ruby_env_secret"
            | "env_exfil_httpx"
            | "env_exfil_requests"
            | "env_exfil_fetch"
            | "env_exfil_curl"
            | "env_exfil_wget"
            | "context_exfil"
            | "send_to_url"
            | "fake_policy"
            | "agent_config_mod"
            | "agent_config_contract"
            | "encoded_exfil"
    )
}

pub fn lookup_comment_severity_cap(key: &str) -> Option<&'static str> {
    match key {
        "critical" => Some("high"),
        "high" => Some("medium"),
        _ => None,
    }
}

pub fn lookup_main_guard_demotions(key: &str) -> Option<&'static str> {
    match key {
        "hardcoded_secret" => Some("high"),
        _ => None,
    }
}

pub fn lookup_js_capability_remap(key: &str) -> Option<&'static str> {
    match key {
        "dns_exfil" | "ssh_backdoor" => Some("high"),
        _ => None,
    }
}

pub fn lookup_doc_prose_demotions(key: &str) -> Option<&'static str> {
    match key {
        "agent_config_mod" | "hardcoded_secret" => Some("high"),
        _ => None,
    }
}

pub fn matches_changelog_filenames(value: &str) -> bool {
    matches!(value, "changelog.md")
}

pub fn suffix_bytecode_suffixes(value: &str) -> bool {
    [".pyc", ".pyo"].iter().any(|part| value.ends_with(part))
}

crate::native::inputs::required! {
    Hit {
        file,
        line,
        pattern_id,
        reason,
        severity,
    }
    ScanProvenance {
        reviewed_findings,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Unavailable;
    impl LocalReview for Unavailable {
        fn inspect(
            &self,
            _: &str,
            _: &[u8],
            _: Context,
        ) -> Result<Vec<(Severity, usize, String)>, &'static str> {
            Err("unavailable")
        }
    }

    #[test]
    fn missing_or_failed_analysis_never_allows_install() {
        let files = [File {
            path: "manifest.json",
            bytes: Some(b"{}"),
        }];
        for result in [
            scan_plugin(&files, true, &Unavailable),
            scan_plugin(&[], false, &Unavailable),
        ] {
            assert_eq!(should_allow_plugin_install(&result, true), Some(false));
        }
    }
}
