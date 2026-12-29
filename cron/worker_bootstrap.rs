use super::scheduler_worker_env::WorkerEnv;
use std::ffi::OsStr;
use std::path::Path;

pub const WORKER_MARKER: &str = "_AMATERAS_CRON_WORKER_BOOT";

pub fn worker_bootstrap<E>(
    env: &WorkerEnv,
    project: &Path,
    activate: impl FnOnce(&Path) -> Result<(), E>,
) -> Result<(), E> {
    if env
        .get(OsStr::new(WORKER_MARKER))
        .is_some_and(|v| !v.is_empty())
    {
        activate(project)?;
    }
    Ok(())
}

pub fn finish_worker_boot<E>(
    env: &mut WorkerEnv,
    initialize: impl FnOnce() -> Result<(), E>,
) -> Result<(), E> {
    initialize()?;
    env.remove(OsStr::new(WORKER_MARKER));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn marker_is_consumed_only_after_initialization() {
        let mut env = WorkerEnv::new();
        worker_bootstrap::<()>(&env, Path::new("."), |_| panic!()).unwrap();
        env.insert(WORKER_MARKER.into(), "1".into());
        assert_eq!(worker_bootstrap(&env, Path::new("."), |_| Err(1)), Err(1));
        assert_eq!(finish_worker_boot(&mut env, || Err(2)), Err(2));
        assert_eq!(env.len(), 1);
        finish_worker_boot(&mut env, || Ok::<_, ()>(())).unwrap();
        assert!(env.is_empty());
    }
}
