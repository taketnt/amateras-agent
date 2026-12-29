//! One-shot macOS launch plans. A local host applies its own execution policy.
//! No launcher identity substitution or inherited client credentials.
use std::path::{Path, PathBuf};

pub const LABEL_PREFIX: &str = "com.taketnt.amateras.runtime.";
const POLL_INTERVAL_S: f64 = 0.5;

fn budget(now: f64, deadline: Option<f64>, cap: f64) -> f64 {
    match deadline {
        Some(d) if !d.is_finite() || !now.is_finite() => 0.0,
        Some(d) => (d - now).clamp(0.0, cap),
        None => cap,
    }
}

pub struct Output {
    pub code: i32,
    pub stdout: String,
}

pub struct Plan {
    pub label: String,
    pub domain: String,
    pub working_directory: PathBuf,
    pub log_path: PathBuf,
    pub plist: PathBuf,
    pub arguments: Vec<String>,
    pub run_at_load: bool,
    pub keep_alive: bool,
}

pub trait LaunchHost {
    fn now(&self) -> f64;
    fn uid(&self) -> u32;
    fn job_nonce(&self) -> [u8; 6];
    fn list(&self, timeout: f64) -> Option<Output>;
    fn remove_finished(&self, label: &str, timeout: f64);
    fn inspect(&self, target: &str, timeout: f64) -> Option<Output>;
    fn first_child(&self, pid: u32, timeout: f64) -> Option<u32>;
    /// Authorize executable and paths, supply only approved local settings.
    /// Use exclusive 0600 creation and unlink the transient plist on every exit.
    fn bootstrap(&self, plan: &Plan, timeout: f64) -> bool;
}

pub struct GatewayJob {
    pub target: String,
    pub pid: Option<u32>,
    deadline: Option<f64>,
    status: Option<i32>,
    checked: Option<f64>,
}

fn number(s: &str, key: &str) -> Option<i32> {
    s.lines().find_map(|line| {
        let rest = line.trim_start().strip_prefix(key)?;
        let n = rest
            .trim_start_matches('-')
            .bytes()
            .take_while(u8::is_ascii_digit)
            .count();
        let end = n + usize::from(rest.starts_with('-'));
        rest.get(..end)?.parse().ok()
    })
}

impl GatewayJob {
    pub fn new(target: String, deadline: Option<f64>) -> Self {
        Self {
            target,
            deadline,
            pid: None,
            status: None,
            checked: None,
        }
    }

    pub fn extend_deadline(&mut self, deadline: f64) {
        self.deadline = Some(deadline);
    }

    pub fn poll(&mut self, host: &impl LaunchHost) -> Option<i32> {
        if self.status.is_some() {
            return self.status;
        }
        let now = host.now();
        if self.checked.is_some_and(|t| now - t < POLL_INTERVAL_S) {
            return None;
        }
        self.checked = Some(now);
        let timeout = budget(now, self.deadline, 5.0);
        if timeout <= 0.0 {
            return None;
        }
        let done = host.inspect(&self.target, timeout)?;
        if done.code != 0 {
            self.status = Some(1);
        } else if let Some(pid) = number(&done.stdout, "pid = ").filter(|p| *p > 0) {
            let wrapper = pid as u32;
            let left = budget(host.now(), self.deadline, 5.0);
            if left > 0.0 && self.pid.is_none_or(|p| p == wrapper) {
                self.pid = host
                    .first_child(wrapper, left)
                    .filter(|p| *p > 0)
                    .or(Some(wrapper));
            }
        } else {
            self.status = number(&done.stdout, "last exit code = ");
        }
        self.status
    }
}

fn remove_finished_jobs(host: &impl LaunchHost, deadline: Option<f64>) {
    let timeout = budget(host.now(), deadline, 10.0);
    if timeout <= 0.0 {
        return;
    }
    let Some(list) = host.list(timeout).filter(|r| r.code == 0) else {
        return;
    };
    for line in list.stdout.lines() {
        let fields: Vec<_> = line.split_whitespace().collect();
        let ["-", _, label] = fields.as_slice() else {
            continue;
        };
        let left = budget(host.now(), deadline, 10.0);
        if left > 0.0
            && label
                .strip_prefix(LABEL_PREFIX)
                .is_some_and(|id| id.len() == 12 && id.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            host.remove_finished(label, left);
        }
    }
}

pub fn start_gateway_job(
    host: &impl LaunchHost,
    command: &[String],
    cwd: &Path,
    log: &Path,
    deadline: Option<f64>,
) -> Option<GatewayJob> {
    if !Path::new(command.first()?).is_absolute() || !cwd.is_absolute() || !log.is_absolute() {
        return None;
    }
    let parent = log.parent()?;
    remove_finished_jobs(host, deadline);
    let nonce = host.job_nonce().map(|b| format!("{b:02x}")).join("");
    let label = format!("{LABEL_PREFIX}{nonce}");
    let domain = format!("gui/{}", host.uid());
    let target = format!("{domain}/{label}");
    let plan = Plan {
        plist: parent.join(format!(".{label}.plist")),
        label,
        domain,
        working_directory: cwd.to_owned(),
        log_path: log.to_owned(),
        arguments: command.to_vec(),
        run_at_load: true,
        keep_alive: false,
    };
    let timeout = budget(host.now(), deadline, 10.0);
    (timeout > 0.0 && host.bootstrap(&plan, timeout)).then(|| GatewayJob::new(target, deadline))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deadlines_and_status_lines() {
        assert_eq!(budget(2.0, None, 5.0), 5.0);
        assert_eq!(budget(2.0, Some(1.0), 5.0), 0.0);
        assert_eq!(budget(2.0, Some(3.0), 5.0), 1.0);
        assert_eq!(number("  pid = 42\n", "pid = "), Some(42));
        assert_eq!(
            number("  last exit code = -9", "last exit code = "),
            Some(-9)
        );
        assert_eq!(number("other pid = 5", "pid = "), None);
    }
}
