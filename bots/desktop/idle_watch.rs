//! Desktop watcher scheduling. Only the host may perform an authorized stop.
use super::runtime::{Launcher, DEFAULT_IDLE_STOP_MINUTES};
pub fn next_check_in(limit: f64, idle: Option<f64>) -> u64 {
    if !limit.is_finite() || limit <= 0.0 {
        return DEFAULT_IDLE_STOP_MINUTES * 60;
    }
    let elapsed = idle.unwrap_or_default();
    let delay = if elapsed < limit {
        limit - elapsed
    } else {
        limit
    };
    delay.max(30.0_f64.min(limit)).ceil() as u64
}
pub fn own_launcher(arg: &str, created: impl FnOnce(u32) -> Option<f64>) -> Option<Launcher> {
    if !arg.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let pid = arg.parse::<u32>().ok()?;
    if pid == 0 {
        return None;
    }
    Some(Launcher {
        pid,
        born: created(pid).filter(|t| t.is_finite()).unwrap_or(-1.),
    })
}
pub const MIN_DELAY_S: f64 = 30.0;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn delays() {
        assert_eq!(next_check_in(10., Some(9.)), 10);
        assert_eq!(next_check_in(120., Some(112.)), 30);
        assert_eq!(next_check_in(120., Some(121.)), 120);
        assert_eq!(next_check_in(0., None), 1800);
    }
}
