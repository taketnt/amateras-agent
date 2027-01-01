use super::desktop_profile::dock_argv;
use crate::approval::context::{ApprovalContext, ScopedGate};
use serde_json::json;
use std::path::Path;

pub fn launch_timeout(timeout: Option<u64>, command_timeout: u64) -> u64 {
    timeout.unwrap_or(command_timeout.max(120))
}
pub fn merge_disable_features(args: &mut Vec<String>) {
    let mut features = Vec::new();
    for arg in args.iter() {
        if let Some(csv) = arg.strip_prefix("--disable-features=") {
            for f in csv.split(',').filter(|s| !s.is_empty()) {
                if !features.contains(&f) {
                    features.push(f);
                }
            }
        }
    }
    if features.is_empty() {
        return;
    }
    let merged = format!("--disable-features={}", features.join(","));
    args.retain(|s| !s.starts_with("--disable-features="));
    args.push(merged);
}
pub fn read_devtools_file(text: &str) -> Option<(u16, String)> {
    let mut lines = text.trim_start_matches('\u{feff}').lines();
    let port = lines.next()?.trim().parse::<u16>().ok()?;
    let path = lines.next()?.trim();
    let raw = format!("ws://127.0.0.1:{port}{path}");
    super::session_cdp::resolve_cdp_override(&raw, None)?;
    Some((port, path.into()))
}
pub fn build_chromium_argv(
    exe: &Path,
    state: &Path,
    headed: bool,
    extra: &[&str],
) -> Result<Vec<String>, &'static str> {
    let mut args = dock_argv(exe, state).ok_or("invalid isolated browser paths")?;
    args.extend([
        "--disable-background-networking".into(),
        "--disable-sync".into(),
        "--disable-default-apps".into(),
    ]);
    if !headed {
        args.push("--headless=new".into());
    }
    for arg in extra {
        match *arg {
            "--mute-audio" | "--disable-gpu" | "--hide-scrollbars" | "--disable-dev-shm-usage" => {
                args.push((*arg).into())
            }
            _ => return Err("unsupported browser argument"),
        }
    }
    merge_disable_features(&mut args);
    args.push("about:blank".into());
    Ok(args)
}
pub struct BrowserApproval<'a> {
    pub gate: &'a mut ScopedGate,
    pub ctx: &'a ApprovalContext,
}
impl BrowserApproval<'_> {
    /// Use only with isolated executable and state paths verified by the trusted host.
    pub fn launch<T>(
        &mut self,
        task: &str,
        exe: &Path,
        state: &Path,
        headed: bool,
        extra: &[&str],
        host: impl FnOnce(&[String]) -> Result<T, &'static str>,
    ) -> Result<T, &'static str> {
        if task.trim().is_empty() {
            return Err("missing task");
        }
        let args = build_chromium_argv(exe, state, headed, extra)?;
        self.gate.authorize(
            self.ctx,
            "browser_launch",
            &json!({"task":task,"argv":args}),
        )?;
        host(&args)
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    pub struct LaunchedBrowser {
        key: String,
        pid: Option<i64>,
        start_time: Option<i64>,
        cdp_url: String,
        http_url: String,
        user_data_dir: String,
        owned: bool,
        ephemeral: bool,
        home_key: String,
        record_name: Option<String> => null,
        foreign: bool => false,
    }
}

pub const ORDERED_CHROMIUM_SANDBOX_BYPASS_ARGS: &[&str] =
    &["--no-sandbox", "--disable-dev-shm-usage"];

crate::native::patterns::compiled!(
    THROWAWAY_DIR_PATTERN,
    r#"^[0-9a-f]{16}-(\d+)(?:-(\d+))?(-n[0-9a-f]{12})?$"#
);

crate::native::inputs::fields! {
    @module result_inputs;
    Record {
        devtools,
        ephemeral,
        owner_pid,
        owner_start_time,
        pid,
        start_time,
        user_data_dir,
    }
}

pub const MIN_FIRST_LAUNCH_TIMEOUT_S: usize = 120;
pub const UNRESPONSIVE_WAIT_S: usize = 10;
pub const POLL_INTERVAL_S: f64 = 0.1;
pub const STDERR_TAIL_CHARS: usize = 1500;

crate::native::inputs::required! {
    Record {
        pid,
        user_data_dir,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Launch {
        timeout,
    }
}

crate::native::inputs::checks! {
    Record {
        devtools_is_not_null ["devtools"] ne => null,
        has_ephemeral ["ephemeral"] truthy,
    }
}
