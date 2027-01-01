//! Bounded log polling. The host supplies bytes or a framed reply, never a shell program.
use super::process_registry::{ProcessKey, RegistryResult};
use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};
pub const UNREACHABLE_GIVE_UP: Duration = Duration::from_secs(120);
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LogDelta {
    pub size: u64,
    pub offset: u64,
    pub exit_code: Option<i32>,
    pub delta: String,
}
fn unsigned(s: &str) -> Option<u64> {
    if s.is_empty() || s.len() > 20 || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse().ok()
}
pub fn parse_log_delta_reply(raw: &str) -> Option<LogDelta> {
    let (header, delta) = raw.split_once('\n').unwrap_or((raw, ""));
    let mut fields = header.trim().split(' ');
    let size = unsigned(fields.next()?)?;
    let offset = unsigned(fields.next()?)?;
    let status = fields.next()?;
    if fields.next().is_some() || offset > size {
        return None;
    }
    let exit_code = if status == "run" {
        None
    } else {
        let n = status.strip_prefix("exit:")?;
        if n.len() > 9 {
            return None;
        }
        Some(if n.is_empty() {
            -1
        } else {
            unsigned(n)? as i32
        })
    };
    Some(LogDelta {
        size,
        offset,
        exit_code,
        delta: delta.into(),
    })
}
pub fn fallback_exit_code(alive: Option<bool>, exit_file: &str) -> Option<i32> {
    if alive != Some(false) {
        return None;
    }
    Some(
        exit_file
            .trim()
            .lines()
            .last()
            .and_then(|s| s.trim().parse().ok())
            .unwrap_or(-1),
    )
}
/// Keep an incomplete UTF-8 suffix for the next poll. Handle file rotation by rewinding.
pub fn log_delta(bytes: &[u8], offset: u64, exit_code: Option<i32>) -> LogDelta {
    let start = usize::try_from(offset)
        .ok()
        .filter(|&n| n <= bytes.len())
        .unwrap_or(0);
    let mut end = bytes.len();
    if exit_code.is_none() {
        let mut tail = &bytes[start..];
        while let Err(err) = std::str::from_utf8(tail) {
            let n = err.valid_up_to();
            if let Some(width) = err.error_len() {
                tail = &tail[n + width..];
            } else {
                end -= tail.len() - n;
                break;
            }
        }
    }
    LogDelta {
        size: end as u64,
        offset: start as u64,
        exit_code,
        delta: String::from_utf8_lossy(&bytes[start..end]).into_owned(),
    }
}
#[derive(Default)]
pub struct Reachability(BTreeMap<(String, u64), Instant>);
impl Reachability {
    pub fn unreachable_tick(
        &mut self,
        key: &ProcessKey,
        not_run: bool,
        now: Instant,
    ) -> RegistryResult<bool> {
        let id = (key.id.clone(), key.generation);
        if !not_run {
            self.0.remove(&id);
            return Ok(false);
        }
        let start = *self.0.entry(id.clone()).or_insert(now);
        if now.saturating_duration_since(start) < UNREACHABLE_GIVE_UP {
            return Ok(true);
        }
        self.0.remove(&id);
        Err("process host unreachable")
    }
}

crate::native::patterns::compiled!(
    HEADER_PATTERN,
    r#"\A(?:([0-9]{1,20}) ([0-9]{1,20}) (?:(run)|exit:([0-9]{0,9})))\z"#
);

crate::native::inputs::fields! {
    @module result_inputs;
    Result {
        output || "",
    }
}

pub const UNREACHABLE_GIVE_UP_S: f64 = 120.0;

crate::native::inputs::fields! {
    @module option_inputs;
    Check {
        output => "",
    }
}

crate::native::inputs::normalized! {
    Check {
        output_strip ["output"] trim false false => "",
    }
    Result {
        output_strip ["output"] trim true true => "",
    }
}
