use super::jobs_time::{now_epoch, utc_iso};
use super::prompt_scan::scan_cron_skill_assembled;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

pub const MAX_DIFF_CHARS: usize = 4000;
pub const MAX_OUTPUT_CHARS: usize = 8000;
pub const MAX_URL_BYTES: usize = 262144;
pub const MAX_URL_REDIRECTS: usize = 5;
pub const URL_TIMEOUT_SECONDS: u64 = 30;
pub const SNAPSHOT_FILENAME: &str = "monitor_last_output.txt";

#[derive(Debug, PartialEq)]
pub struct Observation {
    pub hash: String,
    pub baseline: Option<String>,
    pub output: String,
    pub context_block: String,
}

pub fn hash_monitor_output(output: &str) -> String {
    format!("{:x}", Sha256::digest(output.as_bytes()))
}

fn range(start: usize, len: usize) -> String {
    match len {
        0 => format!("{start},0"),
        1 => (start + 1).to_string(),
        _ => format!("{},{len}", start + 1),
    }
}

/// A single replacement hunk keeps memory bounded for unrelated large inputs.
pub fn build_monitor_diff(old: &str, new: &str) -> String {
    let a: Vec<_> = old.lines().collect();
    let b: Vec<_> = new.lines().collect();
    if a == b {
        return String::new();
    }
    let prefix = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let suffix = a[prefix..]
        .iter()
        .rev()
        .zip(b[prefix..].iter().rev())
        .take_while(|(x, y)| x == y)
        .count();
    let start = prefix.saturating_sub(3);
    let tail = suffix.min(3);
    let left = a.len() - suffix;
    let right = b.len() - suffix;
    let mut lines = vec![
        "--- previous".to_string(),
        "+++ current".to_string(),
        format!(
            "@@ -{} +{} @@",
            range(start, left + tail - start),
            range(start, right + tail - start)
        ),
    ];
    lines.extend(a[start..prefix].iter().map(|s| format!(" {s}")));
    lines.extend(a[prefix..left].iter().map(|s| format!("-{s}")));
    lines.extend(b[prefix..right].iter().map(|s| format!("+{s}")));
    lines.extend(a[left..left + tail].iter().map(|s| format!(" {s}")));
    lines.join("\n")
}

fn field<'a>(job: &'a Value, key: &str) -> Option<&'a str> {
    job[key].as_str().map(str::trim).filter(|s| !s.is_empty())
}

pub fn job_has_monitor(job: &Value) -> bool {
    field(job, "monitor_script").is_some() || field(job, "monitor_url").is_some()
}

fn clipped(text: &str, n: usize, label: &str) -> String {
    let mut chars = text.chars();
    let mut out = chars.by_ref().take(n).collect::<String>();
    if chars.next().is_some() {
        out.push_str(&format!("\n... [{label} truncated]"));
    }
    out
}

fn block(diff: Option<&str>, output: &str) -> String {
    let fence = "\u{60}\u{60}\u{60}";
    let current = format!("### Current output\n\n{fence}\n{output}\n{fence}");
    match diff {
        None => format!("## Monitor Baseline (first run)\n\nThis is the first observation of the monitored source — there is no previous output to diff against.\n\n{current}"),
        Some(d) => format!("## MONITOR CHANGE DETECTED\n\nThe monitored source's output changed since the last run.\n\n### Diff (previous → current)\n\n{fence}diff\n{d}\n{fence}\n\n{current}"),
    }
}

/// No transport is selected implicitly. Hosts must revalidate redirects and
/// enforce the byte and timeout limits before returning any network response.
pub trait MonitorSource {
    fn run_script(
        &self,
        name: &str,
        workdir: Option<&str>,
        interpreter: Option<&str>,
    ) -> Result<String, String>;
    fn fetch_safe_url(
        &self,
        url: &str,
        limit: usize,
        redirects: usize,
        timeout_seconds: u64,
    ) -> Result<Vec<u8>, String>;
    fn last_output(&self, job_id: &str) -> Option<String>;
    fn save_full_text(&self, safe_text: &str) -> String;
}

/// Observations do not advance the baseline until the scheduler admits them.
pub fn check_monitor(
    job: &Value,
    source: &impl MonitorSource,
) -> Result<Option<Observation>, String> {
    let output = if let Some(name) = field(job, "monitor_script") {
        source.run_script(name, field(job, "workdir"), field(job, "interpreter"))?
    } else if let Some(url) = field(job, "monitor_url") {
        let lower = url.to_ascii_lowercase();
        if !lower.starts_with("http://") && !lower.starts_with("https://") {
            return Err(format!("monitor_url must be http(s): {url:?}"));
        }
        let mut bytes =
            source.fetch_safe_url(url, MAX_URL_BYTES, MAX_URL_REDIRECTS, URL_TIMEOUT_SECONDS)?;
        bytes.truncate(MAX_URL_BYTES);
        String::from_utf8_lossy(&bytes).into_owned()
    } else {
        return Err("monitor job has neither monitor_script nor monitor_url".into());
    };
    let hash = hash_monitor_output(&output);
    let baseline = job["monitor_state"]["last_output_hash"]
        .as_str()
        .map(str::to_owned);
    if baseline.as_ref() == Some(&hash) {
        return Ok(None);
    }
    let diff = baseline.as_ref().map(|_| {
        let last = source
            .last_output(job["id"].as_str().unwrap_or_default())
            .unwrap_or_default();
        build_monitor_diff(last.trim_start_matches('\u{feff}'), &output)
    });
    let mut context_block = block(diff.as_deref(), &output);
    let size = context_block.chars().count();
    if size > 100_000 {
        let rest = match scan_cron_skill_assembled(&context_block) {
            Ok(clean) => source.save_full_text(&clean),
            Err(_) => "the rest was withheld by the prompt-injection scan".to_owned(),
        };
        let short = diff.as_ref().map(|s| clipped(s, MAX_DIFF_CHARS, "diff"));
        context_block = block(
            short.as_deref(),
            &clipped(&output, MAX_OUTPUT_CHARS, "output"),
        );
        context_block.push_str(&format!("\n\n[cut from {size} chars; {rest}]"));
    }
    Ok(Some(Observation {
        hash,
        baseline,
        output,
        context_block,
    }))
}

/// Call while holding the jobs lock. Never publish a stale snapshot.
pub fn commit_staged_monitor_state(
    job: &mut Value,
    staged: &Observation,
    owner: Option<&str>,
    publish: impl FnOnce(&str) -> std::io::Result<()>,
) -> bool {
    if !job.is_object()
        || owner.is_some_and(|id| job["fire_claim"]["by"] != id)
        || job["monitor_state"]["last_output_hash"].as_str() != staged.baseline.as_deref()
        || hash_monitor_output(&staged.output) != staged.hash
    {
        return false;
    }
    let _ = publish(&staged.output);
    job["monitor_state"] =
        json!({"last_output_hash":staged.hash,"last_changed_at":utc_iso(now_epoch())});
    true
}

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    pub struct MonitorOutcome {
        ok: bool,
        changed: bool => false,
        first_run: bool => false,
        context_block: Option<String> => null,
        error: Option<String> => null,
        staged: Option<serde_json::Map<String, serde_json::Value>> => null,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Job {
        fire_claim,
        id || "",
        interpreter,
        monitor_state,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    RawState {
        last_output_hash,
    }
}

crate::native::inputs::required! {
    Job {
        monitor_state,
    }
    Staged {
        baseline,
        hash,
        output,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Claim {
        by,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn diff_and_commit_fence() {
        assert_eq!(
            build_monitor_diff("", "a"),
            "--- previous\n+++ current\n@@ -0,0 +1 @@\n+a"
        );
        let mut job = json!({"fire_claim":{"by":"new"}});
        let staged = Observation {
            hash: hash_monitor_output("a"),
            output: "a".into(),
            baseline: None,
            context_block: String::new(),
        };
        assert!(!commit_staged_monitor_state(
            &mut job,
            &staged,
            Some("old"),
            |_| panic!()
        ));
        assert!(commit_staged_monitor_state(
            &mut job,
            &staged,
            Some("new"),
            |_| Ok(())
        ));
        assert!(!commit_staged_monitor_state(
            &mut job,
            &staged,
            None,
            |_| panic!()
        ));
    }
}
