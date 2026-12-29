//! Native detached restart handoff. No shell or inherited credentials.
use crate::gateway::{
    restart_launch::{plan_detached_restart, DetachedRestart, LaunchContext},
    restart_watcher_env::Wait,
    status_pid_records::ProcessState,
};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Platform {
    Windows,
    Mac,
    Posix,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    WindowsBreakaway,
    WindowsDetached,
    Launchd,
    NewSession,
}

pub struct Watcher {
    plan: DetachedRestart,
    platform: Platform,
}

pub fn watcher_source(
    context: &LaunchContext<'_>,
    platform: Platform,
    resolve_verified: impl FnOnce(&Path) -> Option<PathBuf>,
) -> Option<Watcher> {
    let ctx = LaunchContext {
        home: context.home,
        executable: context.executable,
        environment: context.environment,
        parent_record: context.parent_record,
        restart_after_s: if platform == Platform::Windows {
            context.restart_after_s
        } else {
            1.0
        },
    };
    let mut plan = plan_detached_restart(&ctx, platform == Platform::Windows, resolve_verified)?;
    plan.context.log_path = context.home.join("logs/gateway-stdio.log");
    Some(Watcher { plan, platform })
}

impl Watcher {
    /// POSIX has no deadline. Windows takeover after timeout requires explicit host approval.
    pub fn poll(
        &mut self,
        elapsed: Duration,
        probe: impl FnOnce(u32) -> ProcessState,
        approve_takeover: impl FnOnce(u32) -> bool,
        mut launch: impl FnMut(&DetachedRestart, Method) -> Result<(), String>,
    ) -> Result<Option<Wait>, String> {
        let elapsed = if self.platform == Platform::Windows {
            elapsed
        } else {
            Duration::ZERO
        };
        let Some(wait) = self.plan.poll(elapsed, probe) else {
            return Ok(None);
        };
        let ready = matches!(wait, Wait::Ready | Wait::Replaced)
            || (wait == Wait::Deadline
                && self.platform == Platform::Windows
                && approve_takeover(self.plan.parent_pid));
        if ready {
            let (preferred, fallback) = match self.platform {
                Platform::Windows => (Some(Method::WindowsBreakaway), Method::WindowsDetached),
                Platform::Mac => (Some(Method::Launchd), Method::NewSession),
                Platform::Posix => (None, Method::NewSession),
            };
            // Only report Err for a confirmed failure to start.
            if preferred.is_none_or(|method| launch(&self.plan, method).is_err()) {
                launch(&self.plan, fallback)?;
            }
        }
        Ok(Some(wait))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn recycled_pid_is_not_a_second_launch() {
        let root = std::env::temp_dir();
        let binary = root.join("amateras");
        let ctx = LaunchContext {
            home: &root,
            executable: &binary,
            environment: &Default::default(),
            parent_record: &json!({"pid":42,"start_time":10}),
            restart_after_s: 1.0,
        };
        let mut watcher = watcher_source(&ctx, Platform::Windows, |p| Some(p.into())).unwrap();
        let mut methods = Vec::new();
        let wait = watcher
            .poll(
                Duration::ZERO,
                |_| ProcessState::Running(11.0),
                |_| false,
                |_, m| {
                    methods.push(m);
                    if m == Method::WindowsBreakaway {
                        Err("denied".into())
                    } else {
                        Ok(())
                    }
                },
            )
            .unwrap();
        assert_eq!(wait, Some(Wait::Replaced));
        assert_eq!(methods, [Method::WindowsBreakaway, Method::WindowsDetached]);
        assert!(watcher
            .poll(Duration::ZERO, |_| panic!(), |_| panic!(), |_, _| panic!())
            .unwrap()
            .is_none());
    }
}
