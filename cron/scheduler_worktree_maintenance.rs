use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Condvar, LazyLock, Mutex};
use std::time::{Duration, Instant};

pub const SWEEP_WAIT_SECONDS: u64 = 120;
static BUSY: Mutex<bool> = Mutex::new(false);
static FREE: Condvar = Condvar::new();
static LAST: LazyLock<Mutex<HashMap<PathBuf, Instant>>> = LazyLock::new(Mutex::default);

pub struct SweepSlot(());
impl Drop for SweepSlot {
    fn drop(&mut self) {
        *BUSY.lock().unwrap() = false;
        FREE.notify_one();
    }
}

pub fn claim_sweep_slot(wait: Option<Duration>) -> Option<SweepSlot> {
    let wait = wait.unwrap_or(Duration::from_secs(SWEEP_WAIT_SECONDS));
    let (mut busy, _) = FREE
        .wait_timeout_while(BUSY.lock().unwrap(), wait, |held| *held)
        .unwrap();
    if *busy {
        return None;
    }
    *busy = true;
    Some(SweepSlot(()))
}

pub fn claim_due_worktree_repos(
    repos: impl IntoIterator<Item = PathBuf>,
    interval: Duration,
) -> Vec<PathBuf> {
    let now = Instant::now();
    let mut last = LAST.lock().unwrap();
    repos
        .into_iter()
        .filter(|repo| {
            let key = repo.canonicalize().unwrap_or_else(|_| repo.clone());
            if last
                .get(&key)
                .is_some_and(|stamp| now.saturating_duration_since(*stamp) < interval)
            {
                return false;
            }
            last.insert(key, now);
            true
        })
        .collect()
}

pub fn run_sweep<E>(
    discover: impl FnOnce() -> Result<Vec<PathBuf>, E>,
    interval: Duration,
    wait: Option<Duration>,
    mut prune: impl FnMut(PathBuf) -> Result<(), E>,
) {
    let Some(_slot) = claim_sweep_slot(wait) else {
        return;
    };
    if let Ok(repos) = discover() {
        for repo in claim_due_worktree_repos(repos, interval) {
            let _ = prune(repo);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn contention_and_failure_do_not_leak_slot() {
        let guard = claim_sweep_slot(None).unwrap();
        assert!(claim_sweep_slot(Some(Duration::ZERO)).is_none());
        drop(guard);
        let mut seen = Vec::new();
        run_sweep(
            || Ok(vec!["a".into(), "a".into(), "b".into()]),
            Duration::from_secs(60),
            None,
            |p| {
                seen.push(p);
                Err(())
            },
        );
        assert_eq!(seen.len(), 2);
        assert!(claim_sweep_slot(Some(Duration::ZERO)).is_some());
    }
}
