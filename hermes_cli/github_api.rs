//! Anonymous GitHub reads for explicit source checks. No login discovery.
use serde_json::Value;
use std::{
    io::Read,
    process::{Command, Stdio},
};

pub fn describe_github_failure(
    status: u16,
    remaining: Option<u64>,
    reset: Option<u64>,
    now: u64,
) -> String {
    if matches!(status, 403 | 429) && remaining == Some(0) {
        let minutes = reset.unwrap_or(0).saturating_sub(now).div_ceil(60);
        let when = match minutes {
            0 => "within an hour".to_owned(),
            1 => "in about a minute".to_owned(),
            n => format!("in about {n} minutes"),
        };
        format!("GitHub API rate limit reached (HTTP {status}). Try again {when}.")
    } else if status >= 500 {
        format!("GitHub API temporarily unavailable (HTTP {status}).")
    } else {
        format!("api.github.com answered HTTP {status}.")
    }
}

pub trait Reader {
    fn get(&mut self, path: &str) -> Result<Value, String>;
}

pub struct PublicReader;
impl Reader for PublicReader {
    fn get(&mut self, path: &str) -> Result<Value, String> {
        if ![
            "commits/",
            "compare/",
            "releases/",
            "releases?",
            "git/ref/heads/",
            "git/ref/tags/",
            "git/tags/",
        ]
        .iter()
        .any(|p| path.starts_with(*p))
            || path.contains("..") && !path.starts_with("compare/")
            || path.contains("//")
            || path.split('/').any(|s| matches!(s, "." | ".."))
            || !path
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_-./+?=&".contains(&b))
        {
            return Err("invalid public API path".into());
        }
        let url = format!(
            "https://api.github.com/repos/{}/{path}",
            super::source_releases::OFFICIAL_REPOSITORY
        );
        let curl = if cfg!(windows) {
            r"C:\Windows\System32\curl.exe"
        } else {
            "/usr/bin/curl"
        };
        let mut cmd = Command::new(curl);
        cmd.env_clear();
        #[cfg(windows)]
        if let Some(root) = std::env::var_os("SystemRoot") {
            cmd.env("SystemRoot", root);
        }
        let mut child = cmd
            .args([
                "--disable",
                "--silent",
                "--globoff",
                "--proto",
                "=https",
                "--max-time",
                "10",
                "--max-filesize",
                "4194304",
                "--user-agent",
                "amateras-agent",
                "--header",
                "Accept: application/vnd.github+json",
                "--write-out",
                "\n%{http_code}",
                "--url",
                &url,
            ])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()
            .map_err(|_| "system curl is required for an explicit GitHub check")?;
        let limit = super::release_channels::MAX_METADATA + 4;
        let mut data = Vec::new();
        let read = child
            .stdout
            .take()
            .expect("piped stdout")
            .take(limit as u64 + 1)
            .read_to_end(&mut data);
        if read.is_err() || data.len() > limit {
            let _ = child.kill();
            let _ = child.wait();
            return Err("invalid or oversized GitHub response".into());
        }
        let status = child.wait().map_err(|e| e.to_string())?;
        if status.code() == Some(28) {
            return Err("GitHub did not respond within 10 seconds".into());
        }
        if !status.success() {
            return Err("could not retrieve GitHub metadata".into());
        }
        let text = std::str::from_utf8(&data).map_err(|_| "invalid response encoding")?;
        let (body, code) = text
            .rsplit_once('\n')
            .ok_or("missing GitHub response code")?;
        let code = code
            .parse::<u16>()
            .map_err(|_| "invalid GitHub response code")?;
        if code != 200 {
            return Err(describe_github_failure(code, None, None, 0));
        }
        serde_json::from_str(body).map_err(|_| "invalid GitHub response".into())
    }
}

pub const GH_CLI_TIMEOUT_SECONDS: usize = 3;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn limits_and_paths() {
        assert!(describe_github_failure(403, Some(0), Some(130), 60).contains("2 minutes"));
        assert!(PublicReader.get("commits/../../private").is_err());
        assert!(PublicReader.get("https://example.invalid").is_err());
    }
}
