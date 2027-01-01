//! Profile-local GitHub pull request previews. The host supplies a reader
//! bound to one authorization scope. No token is used as a cache key.
use crate::agent::retry_utils::http_date_timestamp;
use regex_lite::Regex;
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, HashMap, VecDeque},
    sync::{Arc, Condvar, LazyLock, Mutex},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reference {
    owner: String,
    repo: String,
    number: u32,
}
impl Reference {
    pub fn new(owner: &str, repo: &str, number: &str) -> Result<Self, u16> {
        let (owner, repo, number) = (owner.trim(), repo.trim(), number.trim());
        if owner.is_empty()
            || owner.len() > 39
            || owner.starts_with('-')
            || owner.ends_with('-')
            || owner.contains("--")
            || !owner
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
            || matches!(repo, "" | "." | "..")
            || repo.len() > 100
            || !repo
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b".-_".contains(&b))
            || number.len() > 10
            || number.starts_with('0')
            || !number.bytes().all(|b| b.is_ascii_digit())
        {
            return Err(400);
        }
        let number = number
            .parse::<u32>()
            .ok()
            .filter(|n| *n > 0 && *n <= i32::MAX as u32)
            .ok_or(400u16)?;
        Ok(Self {
            owner: owner.into(),
            repo: repo.into(),
            number,
        })
    }
    pub fn api_url(&self) -> String {
        format!(
            "https://api.github.com/repos/{}/{}/pulls/{}",
            self.owner, self.repo, self.number
        )
    }
    fn key(&self) -> String {
        format!(
            "{}/{}/{}",
            self.owner.to_ascii_lowercase(),
            self.repo.to_ascii_lowercase(),
            self.number
        )
    }
    pub fn normalize(&self, raw: &Value) -> Result<Value, u16> {
        let title = raw["title"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or(502u16)?;
        let base = &raw["base"]["repo"];
        let (owner, repo) = base["full_name"]
            .as_str()
            .and_then(|s| s.split_once('/'))
            .filter(|(o, r)| Self::new(o, r, "1").is_ok())
            .unwrap_or((&self.owner, &self.repo));
        let draft = raw["draft"] == true;
        let merged =
            raw["merged"] == true || raw["merged_at"].as_str().is_some_and(|v| !v.is_empty());
        let state = if merged {
            "merged"
        } else if raw["state"]
            .as_str()
            .is_some_and(|s| s.eq_ignore_ascii_case("closed"))
        {
            "closed"
        } else if draft {
            "draft"
        } else {
            "open"
        };
        let number = self.number;
        let url = format!("https://github.com/{owner}/{repo}/pull/{number}");
        let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
        Ok(
            json!({"owner":owner,"repo":repo,"number":number,"title":title,"state":state,"draft":draft,"merged":merged,
            "headRef":text(&raw["head"]["ref"]),"baseRef":text(&raw["base"]["ref"]),"author":text(&raw["user"]["login"]),
            "bodyExcerpt":body_excerpt(raw["body"].as_str().unwrap_or_default(),280),
            "url":url,"isPrivate":base["private"]==true,"additions":raw["additions"].as_i64(),"deletions":raw["deletions"].as_i64(),
            "changedFiles":raw["changed_files"].as_i64(),"updatedAt":text(&raw["updated_at"])}),
        )
    }
}

fn uncomment(mut s: &str) -> String {
    let mut out = String::new();
    while let Some((before, rest)) = s.split_once("<!--") {
        out.push_str(before);
        let Some((_, after)) = rest.split_once("-->") else {
            return out;
        };
        out.push(' ');
        s = after;
    }
    out.push_str(s);
    out
}
pub fn body_excerpt(body: &str, limit: usize) -> String {
    static IMAGE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"!\[[^\]\n]{0,256}\]\([^)\s]{0,512}\)").unwrap());
    static LINK: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\[([^\]\n]{1,256})\]\([^)\s]{0,512}\)").unwrap());
    static TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"</?[A-Za-z][^>]{0,256}>").unwrap());
    let raw = uncomment(&body.chars().take(8192).collect::<String>());
    let no_images = IMAGE.replace_all(&raw, " ");
    let links = LINK.replace_all(&no_images, "$1");
    let tags = TAG.replace_all(&links, " ");
    let text = tags
        .lines()
        .filter(|line| {
            let start = line.trim_start();
            let count = start.bytes().take_while(|&c| c == b'#').count();
            let heading = (1..=6).contains(&count)
                && start[count..]
                    .chars()
                    .next()
                    .is_none_or(char::is_whitespace);
            !(heading && line.len() - start.len() <= 3)
        })
        .collect::<Vec<_>>()
        .join("\n")
        .replace("**", "")
        .replace("__", "")
        .replace('\u{60}', "");
    let normalized = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let Some((end, _)) = normalized.char_indices().nth(limit) else {
        return normalized;
    };
    let prefix = &normalized[..end];
    let cut = prefix
        .rsplit_once(' ')
        .map_or(prefix, |(before, _)| before)
        .trim_end_matches([' ', ',', ';', ':', '.', '-']);
    format!("{}…", if cut.is_empty() { prefix } else { cut })
}

#[derive(Default)]
pub struct Reply {
    pub status: u16,
    pub headers: BTreeMap<String, String>,
    pub data: Value,
}
impl Reply {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.trim())
    }
    fn number(&self, name: &str) -> Option<f64> {
        self.header(name)?
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite())
    }
    pub fn limited(&self) -> bool {
        self.status == 429
            || self.status == 403
                && (self.header("retry-after").is_some()
                    || self.header("x-ratelimit-remaining") == Some("0"))
    }
    pub fn cooldown(&self, wall: f64) -> Option<Duration> {
        let reset = self
            .number("x-ratelimit-reset")
            .map(|t| t - wall)
            .unwrap_or(60.);
        let seconds = if self.limited() {
            self.number("retry-after")
                .or_else(|| Some(http_date_timestamp(self.header("retry-after")?)? - wall))
                .unwrap_or(reset)
        } else if (200..300).contains(&self.status) {
            let limit = self.number("x-ratelimit-limit")?;
            if limit <= 0. || self.number("x-ratelimit-remaining")? >= limit * 0.1 {
                return None;
            }
            reset
        } else {
            return None;
        };
        Some(Duration::from_secs_f64(if seconds.is_finite() {
            seconds.clamp(60., 3600.)
        } else {
            60.
        }))
    }
}

pub trait Reader: Sync {
    fn fetch(&self, reference: &Reference) -> Reply;
    fn now(&self) -> Instant {
        Instant::now()
    }
    fn wall(&self) -> f64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs_f64()
    }
}

/// A budget can be shared by anonymous readers without sharing results.
pub struct Budget {
    burst: f64,
    interval: f64,
    state: Mutex<Bucket>,
}
#[derive(Default)]
struct Bucket {
    balance: f64,
    last: Option<Instant>,
    blocked_until: Option<Instant>,
}
impl Budget {
    pub fn new(authenticated: bool) -> Self {
        let (burst, interval) = if authenticated {
            (30., 6.)
        } else {
            (10., 120.)
        };
        Self {
            burst,
            interval,
            state: Mutex::new(Bucket {
                balance: burst,
                ..Default::default()
            }),
        }
    }
    pub fn admit(&self, now: Instant) -> bool {
        let Ok(mut state) = self.state.lock() else {
            return false;
        };
        if state.blocked_until.is_some_and(|until| now < until) {
            return false;
        }
        if let Some(last) = state.last {
            let elapsed = now.saturating_duration_since(last);
            state.balance = (state.balance + elapsed.as_secs_f64() / self.interval).min(self.burst);
        }
        state.last = Some(now.max(state.last.unwrap_or(now)));
        if state.balance < 1. {
            return false;
        }
        state.balance -= 1.;
        true
    }
    pub fn cooldown(&self, now: Instant, delay: Duration) {
        if let Ok(mut state) = self.state.lock() {
            state.blocked_until = state.blocked_until.max(now.checked_add(delay));
        }
    }
}
type Outcome = Result<Value, u16>;
struct Entry {
    until: Instant,
    result: Outcome,
}
#[derive(Default)]
struct Pending {
    ready: Condvar,
    value: Mutex<Option<Outcome>>,
}
impl Pending {
    fn wait(&self) -> Outcome {
        let guard = self.value.lock().map_err(|_| 502u16)?;
        let (value, _) = self
            .ready
            .wait_timeout_while(guard, Duration::from_secs(34), |v| v.is_none())
            .map_err(|_| 502u16)?;
        value.clone().unwrap_or(Err(502))
    }
}
#[derive(Default)]
struct Cache {
    entries: VecDeque<(String, Entry)>,
    pending: HashMap<String, Arc<Pending>>,
}
/// Keep one instance per profile and credential scope. Drop it when the
/// grant changes. Reader calls happen outside the cache lock.
pub struct Previews<'a> {
    profile: String,
    reader: &'a dyn Reader,
    budget: &'a Budget,
    cache: Mutex<Cache>,
    free: Condvar,
}
impl<'a> Previews<'a> {
    pub fn profile(&self) -> &str {
        &self.profile
    }
    pub fn new(profile: &str, reader: &'a dyn Reader, budget: &'a Budget) -> Self {
        Self {
            profile: profile.into(),
            reader,
            budget,
            cache: Mutex::new(Cache::default()),
            free: Condvar::new(),
        }
    }
    fn request(&self, id: &Reference, stale: Option<Value>) -> (Outcome, u64) {
        if !self.budget.admit(self.reader.now()) {
            return (stale.ok_or(429), 0);
        }
        let response = self.reader.fetch(id);
        if let Some(delay) = response.cooldown(self.reader.wall()) {
            self.budget.cooldown(self.reader.now(), delay)
        }
        if response.limited() {
            return (stale.ok_or(429), 0);
        }
        match response.status {
            200..=299 => match id.normalize(&response.data) {
                Ok(v) => {
                    let ttl = if matches!(v["state"].as_str(), Some("closed" | "merged")) {
                        1800
                    } else {
                        300
                    };
                    (Ok(v), ttl)
                }
                Err(code) => (Err(code), 60),
            },
            404 => (Err(404), 600),
            401 | 403 => (Err(404), 60),
            _ => (Err(502), 60),
        }
    }
    pub fn get(&self, id: &Reference) -> Outcome {
        let key = id.key();
        let mut cache = self.cache.lock().map_err(|_| 502u16)?;
        let deadline = Instant::now() + Duration::from_secs(34);
        let (flight, stale) = loop {
            let mut stale = None;
            if let Some(i) = cache.entries.iter().position(|(k, _)| k == &key) {
                let (_, entry) = cache.entries.remove(i).ok_or(502u16)?;
                let result = entry.result.clone();
                let valid = entry.until > self.reader.now();
                cache.entries.push_back((key.clone(), entry));
                if valid {
                    return result;
                }
                stale = result.ok();
            }
            if let Some(shared) = cache.pending.get(&key).cloned() {
                drop(cache);
                return shared.wait();
            }
            if cache.pending.len() < super::web_routers::git::GITHUB_PR_MAX_CONCURRENT {
                let pending = Arc::new(Pending::default());
                cache.pending.insert(key.clone(), pending.clone());
                break (pending, stale);
            }
            let left = deadline.saturating_duration_since(Instant::now());
            let (guard, timeout) = self.free.wait_timeout(cache, left).map_err(|_| 502u16)?;
            if timeout.timed_out() {
                return Err(502);
            }
            cache = guard;
        };
        drop(cache);
        let (result, ttl) =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.request(id, stale)))
                .unwrap_or((Err(502), 60));
        let until = self.reader.now() + Duration::from_secs(ttl);
        let mut cache = self.cache.lock().map_err(|_| 502u16)?;
        if ttl != 0 {
            cache.entries.retain(|(k, _)| k != &key);
            cache.entries.push_back((
                key.clone(),
                Entry {
                    until,
                    result: result.clone(),
                },
            ));
            if cache.entries.len() > 256 {
                cache.entries.pop_front();
            }
        }
        cache.pending.remove(&key);
        *flight.value.lock().map_err(|_| 502u16)? = Some(result.clone());
        flight.ready.notify_all();
        self.free.notify_one();
        result
    }
}

/// Anonymous public REST reader. Hosts providing their own authenticated
/// Reader should bind it to the same profile for its entire lifetime.
pub struct PublicGithub;
impl Reader for PublicGithub {
    fn fetch(&self, reference: &Reference) -> Reply {
        use std::{
            io::Read,
            process::{Command, Stdio},
        };
        let executable = if cfg!(windows) {
            r"C:\Windows\System32\curl.exe"
        } else {
            "/usr/bin/curl"
        };
        let mut command = Command::new(executable);
        command.env_clear();
        #[cfg(windows)]
        if let Some(root) = std::env::var_os("SystemRoot") {
            command.env("SystemRoot", root);
        }
        let Ok(mut child) = command
            .args([
                "--disable",
                "--silent",
                "--globoff",
                "--proto",
                "=https",
                "--max-time",
                "8",
                "--max-filesize",
                "4194304",
                "--user-agent",
                "amateras-agent-pr-preview",
                "--header",
                "Accept: application/vnd.github+json",
                "--header",
                "X-GitHub-Api-Version: 2022-11-28",
                "--include",
                "--url",
                &reference.api_url(),
            ])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()
        else {
            return Reply::default();
        };
        let mut bytes = vec![];
        const LIMIT: usize = 4 * 1024 * 1024 + 65536;
        if child
            .stdout
            .take()
            .is_none_or(|s| s.take(LIMIT as u64 + 1).read_to_end(&mut bytes).is_err())
            || bytes.len() > LIMIT
        {
            let _ = child.kill();
            let _ = child.wait();
            return Reply::default();
        }
        if !child.wait().is_ok_and(|status| status.success()) {
            return Reply::default();
        }
        Self::parse(&bytes).unwrap_or_default()
    }
}
impl PublicGithub {
    pub fn parse(bytes: &[u8]) -> Option<Reply> {
        let mut raw = std::str::from_utf8(bytes).ok()?;
        loop {
            let (header, body) = raw.split_once("\r\n\r\n")?;
            let mut lines = header.lines();
            let mut fields = lines.next()?.split_whitespace();
            if !fields.next()?.starts_with("HTTP/") {
                return None;
            }
            let status = fields.next()?.parse::<u16>().ok()?;
            if (100..200).contains(&status) {
                raw = body;
                continue;
            }
            let headers = lines
                .filter_map(|s| s.split_once(':'))
                .filter(|(k, _)| {
                    k.eq_ignore_ascii_case("retry-after")
                        || k.to_ascii_lowercase().starts_with("x-ratelimit-")
                })
                .map(|(k, v)| (k.to_ascii_lowercase(), v.trim().to_string()))
                .collect();
            let data = if status == 200 {
                serde_json::from_str(body).ok()?
            } else {
                Value::Null
            };
            return Some(Reply {
                status,
                headers,
                data,
            });
        }
    }
}
